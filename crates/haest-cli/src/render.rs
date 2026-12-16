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
//! call's input, a server's error and a peer's words all go through
//! [`inert`](fn@inert), so none of them can move the cursor, set a scroll
//! region or recolor what follows (an approval question included).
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
mod event;
mod held;
mod inert;
mod lead;
mod pane;
mod program_status;
#[cfg(test)]
mod screen;
mod spinner;
mod status;
mod steered;
mod stream;
mod themes;
mod thinking;
mod tone;
mod tool;
mod watch;

use std::{collections::VecDeque, io::Write};

use haest::wire::{Framer, Outbound, Path, encode_line};
use serde::Serialize;

#[cfg(test)]
pub(crate) use above::{AFTER_THE_QUESTION, ONCE_FREE};
pub(crate) use above::{AT_ENTER, Above};
pub(crate) use banner::{Mascot, Welcome, effort};
pub(crate) use blocks::NOTHING_CUT;
pub(crate) use call::result_line;
pub(crate) use cost::{SessionSpend, budget, cost_line, share, spend};
pub(crate) use echo::PROMPT;
pub(crate) use event::{EndText, Ending};
/// How the lines haest says count a thing (`2 jobs`, `Killed 1 background
/// job.`): haest-core's one way, which its own texts count by too.
pub(crate) use haest::core::__private::{counted, noun_for};
pub(crate) use haest::wire::Level;
#[cfg(test)]
pub(crate) use inert::hides;
pub(crate) use inert::{TerminalOptions, file_type, first_line, inert, is_a_file};
pub(crate) use lead::Lead;
pub(crate) use program_status::{Asked, Exit, under_screen};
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
    /// `NO_COLOR` is set: lines carry no color, their modifiers stay.
    no_color: bool,
    /// The last thing written to stdout did not end a line.
    open_line: bool,
    /// The failed model call this turn already showed: its turn end does not
    /// say it again.
    shown_error: Option<String>,
    /// While the REPL prompt is open: where a line goes so it lands ABOVE the
    /// prompt, never inside what the human is typing.
    above: Option<Above>,
    /// While the TUI's pane is up: it draws every line (`pane.rs`).
    pane: Option<crate::tui::PaneHandle>,
    /// The pane's prompt waits for a line, as the open line prompt does.
    reading: bool,
    /// The open prompt gives way to a turn that starts by itself, and to
    /// an approval ask (`wake_on_arrival`), so nothing waits for Enter
    /// there.
    wakes: bool,
    /// A turn of the conversation runs, as the last of its own status
    /// frames drawn here says ([`Self::turn_runs`]): the REPL's read that
    /// wakes gives way on it, in the stream's order.
    turn: tokio::sync::watch::Sender<bool>,
    /// The start of the answer's line, kept while the prompt is open (`haest
    /// attach` keeps it open while turns run): it goes above the prompt once
    /// its line ends, or the answer does. A start the prompt closed on stays
    /// kept until its line goes on or ends: on stdout, or above the prompt
    /// opened again.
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
    /// Inputs sent for a turn that wait, as the last status said
    /// (`Snapshot::inputs`).
    inputs: usize,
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
    /// Lines the TUI's pane sent during a turn, oldest first, until each
    /// enters the conversation: drawn as the human's turn then
    /// ([`Self::steering`]).
    steered: VecDeque<String>,
    /// What waited, by its text (`Snapshot::waiting`), as the last status
    /// said: at the line prompt a text that newly waits mid-turn is
    /// announced once (`queued: <text>`, stream.rs).
    waiting: Vec<String>,
    /// The answer is shown [`inert`](fn@inert) too: stdout is not a regular
    /// file, so it may end on this terminal (a pipe into `tee`). Into a file
    /// it goes byte for byte.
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
    /// The columns of the terminal it draws on, asked as each thing is
    /// drawn: a tool call's block takes them, and a line about an ask 80
    /// of them at most ([`crate::mods::about`]).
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
            wakes: false,
            turn: tokio::sync::watch::Sender::new(false),
            answer_line: String::new(),
            framer: Framer::new(uuid::Uuid::new_v4().to_string()),
            agents: AgentLog::default(),
            last_turn: None,
            wall_clock: String::new,
            inputs: 0,
            streamed: false,
            echoes: false,
            answered: false,
            watching: false,
            own: VecDeque::new(),
            steered: VecDeque::new(),
            waiting: Vec::new(),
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

    /// stdout may end on a terminal: the answer is shown [`inert`](fn@inert),
    /// as stderr is.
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

    /// The answer's open line ends: above the prompt while it is open, else
    /// on stdout, with the start the prompt closed on (`answer_line`).
    fn end_line(&mut self) {
        let line = std::mem::take(&mut self.answer_line);
        if self.prompting() && !line.is_empty() {
            self.put_line(Tone::Plain, line);
        } else if self.open_line {
            self.put_out(&(line + "\n"));
        }
        self.open_line = false;
    }

    fn note(&mut self, tone: Tone, text: &str) {
        self.end_line();
        self.put_line(tone, inert(text).into_owned());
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
