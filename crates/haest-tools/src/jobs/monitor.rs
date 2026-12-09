//! The job side of a Monitor (T81): each line the job prints is an event,
//! told to the agent that started it as it comes ([`Shared::tell`](super::task::Shared::tell)),
//! then how the job ended and how many lines it told. One that tells too
//! much is stopped, and one whose timeout ran out says so.
//!
//! The job's stdout and stderr reach it as one stream, so a line one of
//! them prints without its newline can run on into the other's.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use haest_core::tool::truncate_middle;

use super::Job;
use crate::agents::wall_clock;

/// The most lines a Monitor tells in any minute; one more stops it.
pub(crate) const MAX_MONITOR_LINES: usize = 120;
/// The most of one event the agent is told, in characters (the middle cut);
/// a line without its newline that grows this long is told as it is.
const MAX_EVENT_CHARS: usize = 4_000;
const MINUTE: Duration = Duration::from_secs(60);

/// What a Monitor keeps of its job's output, beside the job's own buffer.
pub(super) struct Monitor {
    /// The job is killed once it has run this long.
    pub(super) timeout: Duration,
    /// The timeout ran out: the job was killed for it.
    pub(super) expired: bool,
    /// The line being printed, not ended yet.
    partial: String,
    /// Lines told so far.
    told: usize,
    /// When each line told in the last minute was told, the oldest first.
    recent: VecDeque<Instant>,
}

/// What a chunk of output came to.
#[derive(Debug, PartialEq)]
pub(super) enum Heard {
    /// No whole line yet, or only blank ones.
    Nothing,
    /// Whole lines, to tell as one message.
    Event(String),
    /// Over [`MAX_MONITOR_LINES`] in a minute: the Monitor stops.
    Flood,
}

impl Monitor {
    pub(super) fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            expired: false,
            partial: String::new(),
            told: 0,
            recent: VecDeque::new(),
        }
    }

    /// `chunk` of the job's output, come at `now`: the lines it ends, as
    /// one event.
    pub(super) fn feed(&mut self, chunk: &str, now: Instant) -> Heard {
        self.partial.push_str(chunk);
        let whole = match self.partial.rfind('\n') {
            Some(at) => {
                let rest = self.partial.split_off(at + 1);
                std::mem::replace(&mut self.partial, rest)
            }
            None if self.partial.len() >= MAX_EVENT_CHARS => std::mem::take(&mut self.partial),
            None => return Heard::Nothing,
        };
        self.lines(&whole, now)
    }

    /// The job ended at `now`: its last line, if it printed one without a
    /// newline.
    pub(super) fn rest(&mut self, now: Instant) -> Heard {
        let rest = std::mem::take(&mut self.partial);
        self.lines(&rest, now)
    }

    fn lines(&mut self, text: &str, now: Instant) -> Heard {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            return Heard::Nothing;
        }
        while (self.recent.front()).is_some_and(|&t| now.saturating_duration_since(t) >= MINUTE) {
            self.recent.pop_front();
        }
        if self.recent.len() + lines.len() > MAX_MONITOR_LINES {
            return Heard::Flood;
        }
        self.recent.extend(std::iter::repeat_n(now, lines.len()));
        self.told += lines.len();
        Heard::Event(truncate_middle(&lines.join("\n"), MAX_EVENT_CHARS).0)
    }
}

/// What the agent is told of whole lines `job` printed.
pub(super) fn event_notice(job: &Job, event: &str) -> String {
    format!("[Monitor {} ({})]\n{event}", job.id, job.description)
}

/// What the agent is told when `job` ended on its own or its timeout ran
/// out (a kill it asked for says nothing).
pub(super) fn end_notice(job: &Job, monitor: &Monitor) -> String {
    let lines = match monitor.told {
        1 => "1 line told".to_string(),
        n => format!("{n} lines told"),
    };
    if monitor.expired {
        format!(
            "[Monitor {} ({}) expired after {}, {lines}. Start it again if you still need it.]",
            job.id,
            job.description,
            wall_clock(monitor.timeout)
        )
    } else {
        format!(
            "[Monitor {} ({}) {}, {lines}.]",
            job.id,
            job.description,
            job.state()
        )
    }
}

/// What the agent is told when `job` was stopped for printing too much.
pub(super) fn flood_notice(job: &Job) -> String {
    format!(
        "[Monitor {} ({}) stopped: it printed more than {MAX_MONITOR_LINES} lines in a minute. Start it again with a narrower filter if you still need it.]",
        job.id, job.description
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> Monitor {
        Monitor::new(MINUTE)
    }

    fn event(lines: &[&str]) -> Heard {
        Heard::Event(lines.join("\n"))
    }

    #[test]
    fn a_line_is_told_once_it_ends_and_a_chunk_s_lines_as_one_event() {
        let (mut m, now) = (monitor(), Instant::now());
        assert_eq!(m.feed("one", now), Heard::Nothing);
        assert_eq!(m.feed(" two\nthr", now), event(&["one two"]));
        assert_eq!(m.feed("ee\nfour\nfi", now), event(&["three", "four"]));
        assert_eq!(m.rest(now), event(&["fi"]));
        assert_eq!(m.rest(now), Heard::Nothing);
        assert_eq!(m.told, 4);
    }

    #[test]
    fn blank_lines_are_not_events() {
        let (mut m, now) = (monitor(), Instant::now());
        assert_eq!(m.feed("\n  \n\t\n", now), Heard::Nothing);
        assert_eq!(m.feed("a\n\nb\n", now), event(&["a", "b"]));
        assert_eq!(m.told, 2);
    }

    #[test]
    fn a_line_that_grows_too_long_without_its_newline_is_told_cut() {
        let (mut m, now) = (monitor(), Instant::now());
        let long = "x".repeat(MAX_EVENT_CHARS * 2);
        let Heard::Event(told) = m.feed(&long, now) else {
            panic!("a long line is told before its newline");
        };
        assert!(told.chars().count() < long.len());
        assert_eq!(m.feed("\n", now), Heard::Nothing);
    }

    #[test]
    fn more_lines_than_the_limit_in_any_minute_flood() {
        let (mut m, start) = (monitor(), Instant::now());
        let half = MAX_MONITOR_LINES / 2;
        let lines = |n: usize| "l\n".repeat(n);
        assert!(matches!(m.feed(&lines(half), start), Heard::Event(_)));
        let late = start + MINUTE - Duration::from_secs(1);
        assert!(matches!(m.feed(&lines(half), late), Heard::Event(_)));
        // One more within the minute since `start`.
        assert_eq!(m.feed("l\n", late), Heard::Flood);
        // A minute after `start` its half no longer counts; `late`'s does,
        // though a minute that began at `start` would have ended.
        let soon = start + Duration::from_secs(61);
        assert!(matches!(m.feed(&lines(half), soon), Heard::Event(_)));
        assert_eq!(m.feed("l\n", soon), Heard::Flood);
    }
}
