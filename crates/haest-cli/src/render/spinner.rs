//! The spinner: one line on stderr at a terminal while a turn works, saying
//! what it does ([`TurnStatus`]) and for how long. The renderer draws it on
//! each [`tick`](Renderer::tick) and clears it before anything else is
//! written, so it is only ever the last line, and never left behind.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use super::{
    DIM, Renderer, inert,
    status::{Doing, Phase},
};

/// How often the spinner is drawn again.
pub(crate) const SPIN_EVERY: Duration = Duration::from_millis(80);

/// Its frames, one per [`SPIN_EVERY`].
const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// The most of a tool call's summary it shows: with the frame and the time,
/// the line stays inside an 80-column terminal.
const MAX_LABEL: usize = 56;

/// Back to the start of the line, and erase it.
const CLEAR: &str = "\r\x1b[2K";

/// The spinner's state in a [`Renderer`].
#[derive(Debug, Default)]
pub(super) struct Spinner {
    /// It may be drawn: stderr is a terminal, not --json, and the
    /// `spinner` setting is on.
    pub(super) on: bool,
    /// Its line is on the screen now.
    drawn: bool,
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The spinner is drawn when `on` (the `spinner` setting) and stderr is
    /// a terminal (what [`Renderer::terminal`] reads into `color`), never
    /// with --json.
    pub(crate) fn set_spinner(&mut self, on: bool) {
        self.unspin();
        self.spinner.on = on && self.color && !self.json;
    }

    /// The spinner wants to be drawn again: it is on, and the turn is doing
    /// something it shows.
    pub(crate) fn spinning(&self) -> bool {
        self.spinner.on
            && !self.ended
            && self
                .status
                .phase()
                .is_some_and(|p| p.doing != Doing::Answering)
    }

    /// Draws the spinner as of `now`, if it is to be on the screen; clears
    /// it if not. True while it wants to be drawn again ([`Self::spinning`]).
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        if !self.spinning() {
            self.unspin();
            return false;
        }
        if self.thinking_shows(now) {
            return true;
        }
        let quiet = self.prompting() || self.held.is_some() || self.open_line;
        match self.status.phase().and_then(|p| spin_line(p, now)) {
            Some(line) if !quiet => {
                // Its row of its own: a thought it paused on ends its line.
                self.end_err_line();
                let line = self.paint(DIM, &line);
                // No wrap while it is drawn (`?7l`): a line wider than the
                // terminal is cut, never a second row the clear would miss.
                let _ = write!(self.err, "{CLEAR}\x1b[?7l{line}\x1b[?7h");
                let _ = self.err.flush();
                self.spinner.drawn = true;
            }
            _ => self.unspin(),
        }
        true
    }

    /// What is written next starts a row of its own: the spinner's line is
    /// erased, a thought's line ended.
    pub(super) fn settle(&mut self) {
        self.unspin();
        self.end_err_line();
    }

    /// The spinner's line, if it is on the screen, is erased: whatever is
    /// written next takes its row.
    pub(super) fn unspin(&mut self) {
        if std::mem::take(&mut self.spinner.drawn) {
            let _ = write!(self.err, "{CLEAR}");
            let _ = self.err.flush();
        }
    }
}

/// `⠹ Bash cargo test 12s`: what `phase` does and for how long, as of
/// `now`. None while the answer streams: its text shows the turn working.
fn spin_line(phase: &Phase, now: Instant) -> Option<String> {
    let label = match &phase.doing {
        Doing::Tool(summary) => inert(summary),
        Doing::Thinking => "thinking".into(),
        Doing::Answering => return None,
    };
    let label: String = if label.chars().count() > MAX_LABEL {
        label.chars().take(MAX_LABEL - 1).chain(['…']).collect()
    } else {
        label.into_owned()
    };
    let elapsed = now.saturating_duration_since(phase.since);
    let frame = FRAMES[(elapsed.as_millis() / SPIN_EVERY.as_millis()) as usize % FRAMES.len()];
    Some(format!("{frame} {label} {}", clock(elapsed)))
}

/// `7s`, `2m 05s`, `1h 02m`.
fn clock(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

#[cfg(test)]
mod tests;
