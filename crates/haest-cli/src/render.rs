//! Turning the session's stream into terminal output.
//!
//! stdout carries the ANSWER only (the model's text), so `haest -p ... > out.md`
//! captures exactly that. Everything about the work -- tool calls, thinking,
//! guard notices, errors, the cost line, subagents, the spinner -- goes to
//! stderr. `--json` replaces all of it with one JSON line per frame on stdout,
//! each in haest-wire's envelope (`v`, `sid`, `seq`, `ts`, `path`, then the
//! frame's own fields).
//!
//! Nothing it writes to a terminal can act on it: the model's text, a tool
//! call's input, a server's error and a peer's words all go through [`inert`],
//! so none of them can move the cursor, set a scroll region or recolor what
//! follows (an approval question included).
//!
//! At a terminal the answer is drawn as markdown (`markdown = auto`,
//! [`answer`]); into a file it is the model's text byte for byte.
//!
//! The terminal is told what haest is doing as escape sequences it shows
//! where it likes, never as text ([`program_status`], `term_status = auto`).
//!
//! A tool call is a block: its header, then what it did ([`tool`]); the
//! whole of a cut one is a `/expand` away ([`blocks`]).

mod above;
mod answer;
mod banner;
mod blocks;
mod call;
mod cost;
mod echo;
mod held;
mod inert;
mod lead;
mod pane;
mod program_status;
#[cfg(test)]
mod screen;
mod spinner;
mod status;
mod stream;
mod themes;
mod thinking;
mod tone;
mod tool;
mod watch;

use std::{collections::VecDeque, io::Write, sync::mpsc::Sender, time::Instant};

use haest::{
    LoopEvent, StopReason,
    wire::{Framer, Outbound, Path, encode_line},
};
use serde::Serialize;

pub(crate) use banner::{Mascot, Welcome, effort};
pub(crate) use blocks::NOTHING_CUT;
pub(crate) use call::result_line;
pub(crate) use cost::{SessionSpend, cost_line, count as tokens, spend};
pub(crate) use echo::PROMPT;
pub(crate) use haest::wire::Level;
#[cfg(test)]
pub(crate) use inert::hides;
pub(crate) use inert::{TerminalOptions, file_type, inert, is_a_file};
pub(crate) use lead::Lead;
pub(crate) use program_status::{Asked, Exit, Kind};
#[cfg(test)]
pub(crate) use spinner::STOP;
pub(crate) use spinner::{QUIT, SPIN_EVERY, phase_line, stop_key};
pub(crate) use status::TurnStatus;
pub(crate) use tone::Tone;
pub(crate) use tool::Block;

use self::{
    answer::Drawing,
    held::{Held, Question},
    program_status::{ProgramStatus, Status},
    spinner::Spinner,
    thinking::Thought,
};
use crate::{agents::AgentLog, anvil};

/// How events are written.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches and line state of one private renderer"
)]
pub(crate) struct Renderer<O: Write, E: Write> {
    out: O,
    err: E,
    json: bool,
    color: bool,
    /// `NO_COLOR` is set: lines carry no color, their modifiers stay.
    no_color: bool,
    /// The last thing written to stdout did not end a line.
    open_line: bool,
    /// The failed model call this turn already showed: its turn end does not
    /// say it again.
    shown_error: Option<String>,
    /// While the REPL prompt is open: where a line goes so it lands ABOVE the
    /// prompt, never inside what the human is typing.
    above: Option<Sender<String>>,
    /// While the TUI's pane is up: it draws every line (`pane.rs`).
    pane: Option<crate::tui::PaneHandle>,
    /// The pane's prompt waits for a line, as the open line prompt does.
    reading: bool,
    /// The answer's line not yet ended, while the prompt is open (`haest
    /// attach` keeps it open while turns run): it goes above the prompt
    /// once whole, or when the answer ends.
    answer_line: String,
    /// Numbers the json lines written here directly (not from a stream).
    framer: Framer,
    /// Subagents' names, for their lines.
    agents: AgentLog,
    /// The last turn, for the line that ends it once the session is idle.
    last_turn: Option<cost::Ended>,
    /// The time of day now, as the turn's end says when it was done; empty
    /// where none is known.
    wall_clock: fn() -> String,
    /// Inputs waiting for a turn, as the last status said.
    queued: usize,
    /// The answer's text was written as it streamed (its pieces seen).
    streamed: bool,
    /// The human's turn is drawn as a block (stderr takes escapes).
    echoes: bool,
    /// Answer text reached the screen since the answer last ended: its
    /// end sets it off from what follows.
    answered: bool,
    /// A watcher's view (`haest ctl events`): each input that enters the
    /// conversation is written (at the terminal the human typed it).
    watching: bool,
    /// Lines this terminal sent the conversation it watches (`haest
    /// attach`), oldest first, each with the id of the request that sent
    /// it, until it enters or its request is answered: the prompt shows
    /// them already, so their input is not written again ([`Self::sent`]).
    own: VecDeque<(String, String)>,
    /// The answer is shown [`inert`] too: stdout is not a regular file, so it
    /// may end on this terminal (a pipe into `tee`). Into a file it goes byte
    /// for byte.
    inert_answer: bool,
    /// The terminal's own question, from when it goes into the stream until
    /// it is answered or given up (the prompter brackets the read).
    question: Option<Question>,
    /// The stream this terminal shows has ended: a question asked now is
    /// never drawn.
    ended: bool,
    /// What came after the question while it waited, shown once it is
    /// answered: the question stays the last thing on the screen.
    held: Option<Held>,
    /// The answer drawn as markdown (stdout is a terminal); None: the
    /// model's text as it is.
    drawing: Option<Drawing>,
    /// What the running turn is doing, for the spinner.
    status: TurnStatus,
    spinner: Spinner,
    /// The running turn was asked to stop (the first Ctrl+C): the spinner's
    /// line ends with what a second one does.
    stopping: bool,
    /// The model's thinking on the screen.
    thought: Thought,
    /// What the terminal was told haest is doing.
    program: ProgramStatus,
    /// The columns a tool call's block takes, asked as each is drawn.
    columns: fn() -> usize,
    /// Where haest works: paths inside it are shown relative to it.
    place: Option<crate::place::Place>,
    /// The pane's status rows, kept from the frames whether or not a pane
    /// is up.
    pane_rows: crate::tui::StatusRow,
    /// The whole of the last tool output a block cut, for `/expand`.
    cut: Option<Vec<crate::markdown::Line>>,
    /// How the last row on the screen sets off what comes next.
    gap: blocks::Gap,
}

impl<O: Write, E: Write> Renderer<O, E> {
    pub(crate) fn new(out: O, err: E, json: bool, color: bool) -> Self {
        Self {
            out,
            err,
            json,
            color,
            no_color: false,
            open_line: false,
            shown_error: None,
            above: None,
            pane: None,
            reading: false,
            answer_line: String::new(),
            framer: Framer::new(uuid::Uuid::new_v4().to_string()),
            agents: AgentLog::default(),
            last_turn: None,
            wall_clock: String::new,
            queued: 0,
            streamed: false,
            echoes: false,
            answered: false,
            watching: false,
            own: VecDeque::new(),
            inert_answer: false,
            question: None,
            ended: false,
            held: None,
            drawing: None,
            status: TurnStatus::default(),
            spinner: Spinner::default(),
            stopping: false,
            thought: Thought::default(),
            program: ProgramStatus::default(),
            columns: || 80,
            place: None,
            pane_rows: crate::tui::StatusRow::default(),
            cut: None,
            gap: blocks::Gap::None,
        }
    }

    /// stdout may end on a terminal: the answer is shown [`inert`], as stderr
    /// is.
    pub(crate) fn inert_answer(mut self) -> Self {
        self.inert_answer = true;
        self
    }

    fn paint(&self, tone: Tone, text: &str) -> String {
        let tone = if self.no_color {
            tone.uncolored()
        } else {
            tone
        };
        tone.paint(text, self.color)
    }

    fn end_line(&mut self) {
        if !self.answer_line.is_empty() {
            let line = std::mem::take(&mut self.answer_line);
            self.put_line(Tone::Plain, line);
            self.open_line = false;
            return;
        }
        if self.open_line {
            self.put_out("\n");
            self.open_line = false;
        }
    }

    fn note(&mut self, tone: Tone, text: &str) {
        self.end_line();
        self.put_line(tone, inert(text).into_owned());
    }

    /// `ev` of the conversation's own turn, come at `now`.
    pub(crate) fn event(&mut self, ev: &LoopEvent, now: Instant) {
        if self.json {
            return self.json_line(ev);
        }
        self.status.on(ev, now);
        match ev {
            LoopEvent::TurnEnd {
                stop_reason, error, ..
            } => self.report_end(Status::ended(*stop_reason, error.as_deref())),
            _ => self.report_phase(),
        }
        if let LoopEvent::ThinkingDelta { text } = ev {
            return self.think(text);
        }
        // Whatever the turn does next ends its thought.
        self.end_thinking();
        match ev {
            LoopEvent::TextDelta { text } => {
                self.streamed = true;
                self.answer(text);
            }
            // The narration before the call is whole (what the drawing
            // holds of it is drawn) and ends its line: the spinner takes
            // the next row while the call is written and runs.
            LoopEvent::ToolCallStart { .. } => self.end_answer(),
            LoopEvent::ToolResult {
                call,
                output,
                duration_ms,
                ..
            } => self.tool_result(call, output, *duration_ms),
            LoopEvent::Guard { text } => self.note(Tone::Warning, &format!("! {text}")),
            LoopEvent::Assistant { message } => {
                // Its pieces were not seen (a replay from the ring folds
                // them into the answer): the answer whole.
                if !std::mem::take(&mut self.streamed) {
                    self.answer(&message.text());
                }
                // An answer is whole: the next one (a turn a hook kept going)
                // starts on its own line.
                self.end_answer();
                if let Some(err) = &message.error_message {
                    self.note(Tone::Error, &format!("model call failed: {err}"));
                }
                self.shown_error = message.error_message.clone();
            }
            LoopEvent::User { message } if self.watching => {
                let text = anvil::as_sent(&message.content);
                if !self.own_input(&message.content) && !self.echo(&text) {
                    self.note(Tone::Dim, &format!("{PROMPT}{text}"));
                }
            }
            LoopEvent::TurnEnd {
                stop_reason, error, ..
            } => {
                self.end_answer();
                let shown = self.shown_error.take();
                match (error, *stop_reason == StopReason::Error) {
                    (Some(e), true) if shown.as_ref() != Some(e) => {
                        self.note(Tone::Error, &format!("turn failed: {e}"));
                    }
                    (Some(e), false) => self.note(Tone::Warning, &format!("turn stopped: {e}")),
                    _ => {}
                }
                if *stop_reason == StopReason::Aborted {
                    self.note(Tone::Warning, "interrupted");
                }
            }
            // A model call shows in the spinner, the human typed the input,
            // and a kind newer than this terminal is not shown yet.
            _ => {}
        }
    }

    /// A line for the human: stderr, or a `notice` line on stdout in json mode.
    pub(crate) fn notice(&mut self, level: Level, text: &str) {
        if self.json {
            let text = text.to_string();
            return self.json_line(Outbound::Notice { level, text });
        }
        let tone = match level {
            Level::Warning => Tone::Warning,
            Level::Error => Tone::Error,
            // Info, and a level a newer haest-wire adds: plain.
            _ => Tone::Dim,
        };
        self.note(tone, text);
    }

    /// One line on stdout in json mode: `body`, the stream's next frame.
    fn json_line(&mut self, body: impl Serialize) {
        let frame = self.framer.stamp(Path::main(), body);
        let _ = self.out.write_all(encode_line(&frame).as_bytes());
        let _ = self.out.flush();
    }
}

#[cfg(test)]
pub(crate) mod tests;
