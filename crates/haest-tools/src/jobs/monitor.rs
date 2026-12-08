//! The job side of a Monitor (T81): each line the job prints is an event,
//! told to the agent that started it as it comes ([`Shared::tell`](super::task::Shared::tell)),
//! then how the job ended and how many lines it told. One that tells too
//! much is stopped, and one whose timeout ran out says so.

use std::time::{Duration, Instant};

use haest_core::tool::truncate_middle;

use super::Job;
use crate::agents::wall_clock;

/// The most lines a Monitor tells in a minute; one more stops it.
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
    /// When this minute began, and the lines told in it.
    minute: (Instant, usize),
}

/// What a chunk of output came to.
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
            minute: (Instant::now(), 0),
        }
    }

    /// `chunk` of the job's output: the lines it ends, as one event.
    pub(super) fn feed(&mut self, chunk: &str) -> Heard {
        self.partial.push_str(chunk);
        let whole = match self.partial.rfind('\n') {
            Some(at) => {
                let rest = self.partial.split_off(at + 1);
                std::mem::replace(&mut self.partial, rest)
            }
            None if self.partial.len() >= MAX_EVENT_CHARS => std::mem::take(&mut self.partial),
            None => return Heard::Nothing,
        };
        self.lines(&whole)
    }

    /// The job ended: its last line, if it printed one without a newline.
    pub(super) fn rest(&mut self) -> Heard {
        let rest = std::mem::take(&mut self.partial);
        self.lines(&rest)
    }

    fn lines(&mut self, text: &str) -> Heard {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            return Heard::Nothing;
        }
        let now = Instant::now();
        if now.duration_since(self.minute.0) >= MINUTE {
            self.minute = (now, 0);
        }
        self.minute.1 += lines.len();
        if self.minute.1 > MAX_MONITOR_LINES {
            return Heard::Flood;
        }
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
            "[Monitor {} ({}) expired after {}, {lines}. Start it again if you still need the watch.]",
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
