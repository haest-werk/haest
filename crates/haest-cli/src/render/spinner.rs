//! The spinner: one line on stderr at a terminal while a turn works or the
//! human's /compact runs, saying what runs
//! ([`TurnStatus`](super::status::TurnStatus)), for how long, and how to
//! stop it ([`stop_key`]). The renderer draws it on each
//! [`tick`](Renderer::tick) and clears it before anything else is written,
//! so it is only ever the last line, and never left behind.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use haest::session::Frame;
use unicode_width::UnicodeWidthStr;

use super::{
    Renderer, Tone,
    blocks::Gap,
    inert,
    inert::shortened,
    status::{Doing, Phase},
};

/// How often the spinner is drawn again.
pub(crate) const SPIN_EVERY: Duration = Duration::from_millis(80);

/// Its frames, one per [`SPIN_EVERY`].
const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// The most of a tool call's summary it shows: with the frame and the time,
/// the line stays inside an 80-column terminal.
const MAX_LABEL: usize = 56;

/// What stops the running turn, at the end of the line that says what it
/// does (the spinner's, the TUI's activity row) while one runs: a turn
/// can run for minutes, and nothing else on the screen says how to stop it.
pub(crate) const STOP: &str = "Ctrl+C to stop";

/// What a second Ctrl+C does once the first asked the turn to stop: the
/// turn may take a while to stop (a tool that holds on), and a second
/// press quits haest.
pub(crate) const QUIT: &str = "Ctrl+C again to quit";

/// The key at the end of the line that says what the running turn does:
/// [`STOP`], or [`QUIT`] once a stop was `asked`.
pub(crate) fn stop_key(asked: bool) -> &'static str {
    if asked { QUIT } else { STOP }
}

/// How long the turn works between steps before the spinner says so: the
/// usual moment from one step to the next shows nothing, so `working` never
/// flickers between a tool call and `thinking`.
const WORKING_SHOWS_AFTER: Duration = Duration::from_millis(500);

/// Back to the start of the line, erase it, and wrap long lines again (a
/// draw turns wrapping off).
const CLEAR: &str = "\r\x1b[2K\x1b[?7h";

/// A row up.
const UP: &str = "\x1b[1A";

/// The spinner's state in a [`Renderer`].
#[derive(Debug, Default)]
pub(super) struct Spinner {
    /// It may be drawn ([`Renderer::with_spinner`]).
    on: bool,
    /// Its line is on the screen now.
    drawn: bool,
    /// It is drawn a row below where the next line goes.
    lifted: bool,
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The spinner is drawn when `on` (the caller's checks: the `spinner`
    /// setting, and a stdout that shows the answer in order), stderr is a
    /// terminal (`color`), and never with --json.
    pub(super) fn with_spinner(mut self, on: bool) -> Self {
        self.spinner.on = on && self.color && !self.json;
        self
    }

    /// `frame` of the stream, come at `now`, and the spinner drawn as of
    /// then: what the terminal does with each frame it shows. True while the
    /// spinner is to be drawn again ([`Self::tick`]).
    pub(crate) fn show_frame(&mut self, frame: &Frame, now: Instant) -> bool {
        self.frame(frame, now);
        self.tick(now)
    }

    /// Draws the spinner as of `now` if it is to be on the screen, and
    /// clears it if not. True while it is to be drawn again: the turn does
    /// something the spinner shows. The answer, as it streams, shows the
    /// turn working by itself; the TUI's status row takes its place.
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let spins = |p: &&Phase| {
            self.spinner.on && !self.ended && self.pane.is_none() && p.doing != Doing::Answering
        };
        let Some(line) = self.status.phase().filter(spins).map(|p| spin_line(p, now)) else {
            self.unspin();
            return false;
        };
        let key = stop_key(self.stopping);
        let line = line.map(|line| with_key(line, key, (self.columns)().saturating_sub(1)));
        let quiet = self.prompting() || self.held.is_some() || self.open_line;
        match line {
            Some(line) if !quiet => {
                // Under a block it is a row lower, a blank row between, as
                // anything after a block is (PLAN D85); taken away, it
                // leaves that row as it was, for what comes next to set.
                let lower = !self.spinner.drawn && self.gap == Gap::Block;
                self.spinner.lifted |= lower;
                // No wrap while it is drawn (`?7l`): a line wider than the
                // terminal is cut, never a second row the clear would miss.
                // One write: nothing can come between its parts.
                let drawn = format!(
                    "{CLEAR}{}\x1b[?7l{}\x1b[?7h",
                    if lower { "\n" } else { "" },
                    self.paint(Tone::Dim, &line)
                );
                let _ = self.err.write_all(drawn.as_bytes());
                let _ = self.err.flush();
                self.spinner.drawn = true;
            }
            _ => self.unspin(),
        }
        true
    }

    /// The running turn was asked to stop (`asked`: the first Ctrl+C), or a
    /// new turn started: while it is asked, the spinner's line and the
    /// pane's activity row end with what a second Ctrl+C does ([`QUIT`]).
    pub(crate) fn stopping(&mut self, asked: bool) {
        self.stopping = asked;
        if self.pane_rows.set_stopping(asked)
            && let Some(pane) = &self.pane
        {
            pane.status(&self.pane_rows);
        }
    }

    /// The spinner's line, if it is on the screen, is erased, and the
    /// cursor is back where it was before the spinner: whatever is written
    /// next goes there.
    pub(super) fn unspin(&mut self) {
        if std::mem::take(&mut self.spinner.drawn) {
            let up = if std::mem::take(&mut self.spinner.lifted) {
                UP
            } else {
                ""
            };
            let _ = write!(self.err, "{CLEAR}{up}");
            let _ = self.err.flush();
        }
    }
}

/// `⠹ Bash cargo test 12s`: what `phase` does and for how long, as of
/// `now`. None while there is nothing to draw: the turn has worked between
/// steps only a moment ([`WORKING_SHOWS_AFTER`]), or the answer streams.
fn spin_line(phase: &Phase, now: Instant) -> Option<String> {
    let elapsed = now.saturating_duration_since(phase.since);
    match phase.doing {
        Doing::Working if elapsed < WORKING_SHOWS_AFTER => None,
        Doing::Answering => None,
        _ => Some(phase_line(phase, now)),
    }
}

/// `line` with `key` ([`stop_key`]) after it where the two fit in `width`
/// columns; else `line`, whose own end matters more. Only a conversation's
/// own terminal draws a spinner (`haest attach` and `haest ctl events` draw
/// none; attached, the TUI's activity row says what Ctrl+C stops there),
/// and there Ctrl+C stops what it shows: the turn, or the /compact typed
/// there.
fn with_key(line: String, key: &str, width: usize) -> String {
    let joined = format!("{line} · {key}");
    if joined.width() <= width {
        joined
    } else {
        line
    }
}

/// [`spin_line`] for every phase, the answer streaming too: the TUI's
/// status row shows the answer a line at a time, so the row says the turn
/// answers meanwhile.
pub(crate) fn phase_line(phase: &Phase, now: Instant) -> String {
    let elapsed = now.saturating_duration_since(phase.since);
    let label = inert(phase.doing.words());
    let label = shortened(&label, MAX_LABEL);
    let frame = FRAMES[(elapsed.as_millis() / SPIN_EVERY.as_millis()) as usize % FRAMES.len()];
    format!("{frame} {label} {}", clock(elapsed))
}

/// `7s`, `2m 05s`, `1h 02m`.
pub(super) fn clock(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s / 60 % 60),
    }
}

#[cfg(test)]
mod tests;
