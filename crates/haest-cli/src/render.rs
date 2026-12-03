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
//! so none of them can move the cursor, set a scroll region or recolour what
//! follows (an approval question included).
//!
//! At a terminal the answer is drawn as markdown (`markdown = auto`,
//! [`answer`]); into a file it is the model's text byte for byte.
//!
//! The terminal is told what haest is doing as escape sequences it shows
//! where it likes, never as text ([`program_status`], `term_status = auto`).

mod above;
mod answer;
mod call;
mod cost;
mod held;
mod inert;
mod program_status;
#[cfg(test)]
mod screen;
mod spinner;
mod status;
mod stream;
mod thinking;
mod watch;

use std::{borrow::Cow, collections::VecDeque, io::Write, sync::mpsc::Sender, time::Instant};

use haest::{
    LoopEvent, StopReason, Usage,
    wire::{Framer, Outbound, Path, encode_line},
};
use serde::Serialize;

pub(crate) use call::result_line;
pub(crate) use haest::wire::Level;
#[cfg(test)]
pub(crate) use inert::hides;
pub(crate) use inert::{TerminalOptions, inert, is_a_file};
pub(crate) use program_status::{Asked, Exit, Kind};
pub(crate) use spinner::SPIN_EVERY;

use self::{
    answer::Drawing,
    held::{Held, Question},
    program_status::{ProgramStatus, Status},
    spinner::Spinner,
    status::TurnStatus,
    thinking::Thought,
};
use crate::agents::AgentLog;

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
    /// The last thing written to stdout did not end a line.
    open_line: bool,
    /// The failed model call this turn already showed: its turn end does not
    /// say it again.
    shown_error: Option<String>,
    /// While the REPL prompt is open: where a line goes so it lands ABOVE the
    /// prompt, never inside what the human is typing.
    above: Option<Sender<String>>,
    /// The answer's line not yet ended, while the prompt is open (`haest
    /// attach` keeps it open while turns run): it goes above the prompt
    /// once whole, or when the answer ends.
    answer_line: String,
    /// Numbers the json lines written here directly (not from a stream).
    framer: Framer,
    /// Subagents' names, for their lines.
    agents: AgentLog,
    /// The last turn's usage, for the cost line once the turn is over.
    usage: Option<Usage>,
    /// Inputs waiting for a turn, as the last status said.
    queued: usize,
    /// The answer's text was written as it streamed (its pieces seen).
    streamed: bool,
    /// A watcher's view (`haest ctl events`): each input that enters the
    /// conversation is written (at the terminal the human typed it).
    watching: bool,
    /// Lines this terminal sent the conversation it watches (`haest
    /// attach`), oldest first, until each enters it: the prompt shows them
    /// already, so their input is not written again ([`Self::sent`]).
    own: VecDeque<String>,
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
    /// The model's thinking on the screen.
    thought: Thought,
    /// What the terminal was told haest is doing.
    program: ProgramStatus,
}

const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const YELLOW: &str = "\x1b[33m";
const RESET: &str = "\x1b[0m";

impl<O: Write, E: Write> Renderer<O, E> {
    pub(crate) fn new(out: O, err: E, json: bool, color: bool) -> Self {
        Self {
            out,
            err,
            json,
            color,
            open_line: false,
            shown_error: None,
            above: None,
            answer_line: String::new(),
            framer: Framer::new(uuid::Uuid::new_v4().to_string()),
            agents: AgentLog::default(),
            usage: None,
            queued: 0,
            streamed: false,
            watching: false,
            own: VecDeque::new(),
            inert_answer: false,
            question: None,
            ended: false,
            held: None,
            drawing: None,
            status: TurnStatus::default(),
            spinner: Spinner::default(),
            thought: Thought::default(),
            program: ProgramStatus::default(),
        }
    }

    /// stdout may end on a terminal: the answer is shown [`inert`], as stderr
    /// is.
    pub(crate) fn inert_answer(mut self) -> Self {
        self.inert_answer = true;
        self
    }

    fn paint(&self, color: &str, text: &str) -> String {
        if self.color {
            format!("{color}{text}{RESET}")
        } else {
            text.to_string()
        }
    }

    fn end_line(&mut self) {
        if !self.answer_line.is_empty() {
            let line = std::mem::take(&mut self.answer_line);
            self.put_line(line);
            self.open_line = false;
            return;
        }
        if self.open_line {
            self.put_out("\n");
            self.open_line = false;
        }
    }

    fn note(&mut self, color: &str, text: &str) {
        self.end_line();
        let line = self.paint(color, &inert(text));
        self.put_line(line);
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
            } => self.report(Status::ended(*stop_reason, error.as_deref())),
            _ => self.report_phase(),
        }
        if let LoopEvent::ThinkingDelta { text } = ev {
            return self.think(text, now);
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
            } => {
                let color = if output.is_error { RED } else { DIM };
                self.note(color, &result_line(call, output.is_error, *duration_ms));
            }
            LoopEvent::Guard { text } => self.note(YELLOW, &format!("! {text}")),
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
                    self.note(RED, &format!("model call failed: {err}"));
                }
                self.shown_error = message.error_message.clone();
            }
            LoopEvent::User { message } if self.watching => {
                if !self.own_input(&message.content) {
                    self.note(DIM, &format!("> {}", message.content));
                }
            }
            LoopEvent::TurnEnd {
                stop_reason, error, ..
            } => {
                self.end_answer();
                let shown = self.shown_error.take();
                match (error, *stop_reason == StopReason::Error) {
                    (Some(e), true) if shown.as_ref() != Some(e) => {
                        self.note(RED, &format!("turn failed: {e}"));
                    }
                    (Some(e), false) => self.note(YELLOW, &format!("turn stopped: {e}")),
                    _ => {}
                }
                if *stop_reason == StopReason::Aborted {
                    self.note(YELLOW, "interrupted");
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
        let color = match level {
            Level::Warning => YELLOW,
            Level::Error => RED,
            // Info, and a level a newer haest-wire adds: plain.
            _ => DIM,
        };
        self.note(color, text);
    }

    /// One line on stdout in json mode: `body`, the stream's next frame.
    fn json_line(&mut self, body: impl Serialize) {
        let frame = self.framer.stamp(Path::main(), body);
        let _ = self.out.write_all(encode_line(&frame).as_bytes());
        let _ = self.out.flush();
    }
}

/// `text` cut to `max` characters, its last one `…` when it is cut.
fn shortened(text: &str, max: usize) -> Cow<'_, str> {
    if text.chars().count() > max {
        Cow::Owned(
            text.chars()
                .take(max.saturating_sub(1))
                .chain(['…'])
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
pub(crate) mod tests;
