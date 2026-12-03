//! What haest is doing, told to the terminal it runs on: OSC 7501, the
//! Program Status Protocol (rev 0.4), and an OSC 9;4 progress bar where
//! the terminal is known to draw one. Each is an escape sequence on stderr
//! that the terminal shows where it likes (a tab, a badge), never text.
//!
//! [`ProgramStatus`] keeps what the terminal was told last and makes the
//! bytes of each new report; it follows no event itself. Whatever shows a
//! turn tells it what that turn does: the renderer from the phases the
//! spinner shows ([`TurnStatus`](super::status::TurnStatus)), the
//! terminal's own question, and the turn's end (this file's
//! `impl Renderer`); any other view of a turn can tell it the same.
//!
//! - `working` while a turn runs, its `msg` the phase in words, so it
//!   changes only when the phase does (never on a spinner tick);
//! - `blocked` while the terminal's own question waits (`kind=permission`
//!   for an approval), whatever the turn does meanwhile, its end included;
//! - `done` when the turn answered, `error` when it failed, `idle` when the
//!   human interrupted it or a durable turn waits;
//! - on the way out ([`Exit`]): print mode leaves its `done` or `error` as
//!   it is, for the human to find; anything else is cleared. Under tmux the
//!   terminal outside never sees haest exit, so a `working` left behind
//!   would stay for good.
//!
//! A `msg` never holds a tool call's input or the question's text, only
//! haest's own words and a tool's name: a command may hold a token or a
//! path, and a terminal may push a record to a phone. The support query
//! (`OSC 7501 ; ?`) is never sent: under tmux its reply would reach the
//! pane as text.

mod encode;
mod target;

use std::io::Write;

use haest::StopReason;

pub(crate) use self::target::Target;
use super::Renderer;
use crate::run::Ended;

/// What haest reports: one of OSC 7501's states, with what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    /// At rest, waiting for the human's next instruction: they interrupted
    /// the turn, or a durable turn waits for a time or an event.
    Idle,
    /// A turn runs, doing this ([`Doing::reported`](super::status::Doing::reported)).
    Working(String),
    /// The terminal's own question waits for the human.
    Blocked(Asked),
    /// The turn answered.
    Done,
    /// The turn failed, for this reason (empty: it gives none).
    Error(String),
}

impl Status {
    /// A turn of the conversation's own that stopped for `stop_reason`,
    /// with `error`.
    pub(crate) fn ended(stop_reason: StopReason, error: Option<&str>) -> Self {
        match Ended::of(stop_reason, error.is_some()) {
            Ended::Answered => Self::Done,
            Ended::Interrupted | Ended::Waits => Self::Idle,
            Ended::Failed => Self::Error(error.map_or_else(|| stop_reason.to_string(), Into::into)),
        }
    }

    /// A turn runs: a progress bar goes with it.
    fn runs(&self) -> bool {
        matches!(self, Self::Working(_) | Self::Blocked(_))
    }
}

/// What the terminal's own question asks of the human, as its status says
/// it: never the question's text, which may hold the command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The report's `kind`.
    pub(crate) kind: Kind,
    /// The tool whose call the question holds up (`Bash`), if it holds one
    /// up.
    pub(crate) tool: Option<String>,
}

/// OSC 7501's `kind`: what a `blocked` record waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An approval to run a tool call.
    Permission,
    /// An answer the human types.
    #[expect(
        dead_code,
        reason = "wt/anvil-term asks ANVIL questions at the terminal with it; not on main yet"
    )]
    Question,
}

/// How haest leaves the terminal: the last report it makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
    /// Print mode's run is over: a `done` or `error` reported last stays
    /// as it is (the terminal keeps those past an exit) and nothing is
    /// sent; anything else is cleared.
    Finished,
    /// The human left (Ctrl+D at the prompt, a second Ctrl+C): cleared.
    Quit,
}

/// What the terminal was told, and where reports go.
#[derive(Debug, Default)]
pub(crate) struct ProgramStatus {
    /// None: nothing is reported (`term_status = off`, not a terminal), or
    /// haest has exited.
    to: Option<Target>,
    /// The last status reported; None before the first.
    sent: Option<Status>,
    /// An OSC 9;4 bar is up.
    bar: bool,
}

impl ProgramStatus {
    /// Reports go to the terminal `to` describes; None: none do.
    pub(crate) fn new(to: Option<Target>) -> Self {
        Self {
            to,
            ..Self::default()
        }
    }

    /// The bytes that report `status`; None when it is what the terminal
    /// was told last, or nothing is reported.
    pub(crate) fn report(&mut self, status: Status) -> Option<String> {
        let to = self.to.as_ref()?;
        if self.sent.as_ref() == Some(&status) {
            return None;
        }
        let mut bytes = encode::report(to, Some(&status));
        let runs = status.runs();
        if to.bar && runs != self.bar {
            bytes.push_str(encode::bar(runs));
            self.bar = runs;
        }
        self.sent = Some(status);
        Some(bytes)
    }

    /// [`Self::report`] of a turn working at `doing`, with nothing made
    /// while it stays the same (each piece of a streamed answer asks).
    pub(crate) fn working(&mut self, doing: &str) -> Option<String> {
        let same = matches!(&self.sent, Some(Status::Working(was)) if was == doing);
        if same || self.to.is_none() {
            return None;
        }
        self.report(Status::Working(doing.to_owned()))
    }

    /// The last bytes the terminal gets, as haest exits the way `exit`
    /// says; None when there is nothing to change (it was never told
    /// anything, or a result it keeps stays). Nothing is reported after.
    pub(crate) fn exit(&mut self, exit: Exit) -> Option<String> {
        let to = self.to.take()?;
        let sent = self.sent.take()?;
        if exit == Exit::Finished && matches!(sent, Status::Done | Status::Error(_)) {
            return None;
        }
        let mut bytes = encode::report(&to, None);
        if std::mem::take(&mut self.bar) {
            bytes.push_str(encode::bar(false));
        }
        Some(bytes)
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The status is reported to the terminal `to` describes (None: it is
    /// not), never with --json.
    pub(crate) fn with_program_status(mut self, to: Option<Target>) -> Self {
        self.program = ProgramStatus::new(to.filter(|_| !self.json));
        self
    }

    /// The running turn's phase, reported as `working`. Nothing between
    /// turns, and nothing while the terminal's own question waits: it is
    /// `blocked` until answered.
    pub(super) fn report_phase(&mut self) {
        if self.held.is_some() {
            return;
        }
        if let Some(phase) = self.status.phase() {
            let bytes = self.program.working(phase.doing.reported());
            self.put_report(bytes);
        }
    }

    /// `status`, reported unless the terminal was told it last.
    pub(super) fn report(&mut self, status: Status) {
        let bytes = self.program.report(status);
        self.put_report(bytes);
    }

    /// The turn ended as `status`: reported, or kept with what waits for
    /// the terminal's own question, which stays `blocked` until answered.
    pub(super) fn report_end(&mut self, status: Status) {
        match &mut self.held {
            Some(held) => held.ended = Some(status),
            None => self.report(status),
        }
    }

    /// The terminal's own question was answered or given up: the turn that
    /// runs works on; else the end of the turn that ended while it waited
    /// (`ended`); else (asked between turns) the human is at rest.
    pub(super) fn report_answered(&mut self, ended: Option<Status>) {
        if self.status.phase().is_some() {
            self.report_phase();
        } else {
            self.report(ended.unwrap_or(Status::Idle));
        }
    }

    /// haest exits as `exit` says: the terminal is told the last time.
    pub(crate) fn exit_status(&mut self, exit: Exit) {
        let bytes = self.program.exit(exit);
        self.put_report(bytes);
    }

    /// A report's bytes, straight to stderr: never held behind a question
    /// or sent above the prompt, since it draws nothing.
    fn put_report(&mut self, bytes: Option<String>) {
        if let Some(bytes) = bytes {
            let _ = self.err.write_all(bytes.as_bytes());
            let _ = self.err.flush();
        }
    }
}

#[cfg(test)]
mod tests;
