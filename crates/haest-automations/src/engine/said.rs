//! What happened to a rule and where it stands, in words.

use std::fmt;

use super::{Entry, ExitStatus, Logged, Notice, Status, What};
use crate::Zone;

/// A point in time on this machine's clock: `Dec 9 07:30`.
fn time(at: u64) -> String {
    let wall = Zone::local().wall(at);
    wall.map_or_else(
        || format!("{at} ms"),
        |wall| wall.format("%b %-d %H:%M").to_string(),
    )
}

/// A length of time in its largest units: `2h 5m`, `40s`.
fn length(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    let parts = [
        (s / 86_400, "d"),
        (s % 86_400 / 3600, "h"),
        (s % 3600 / 60, "m"),
    ];
    let parts: Vec<_> = (parts.iter())
        .filter(|(n, _)| *n > 0)
        .map(|(n, unit)| format!("{n}{unit}"))
        .collect();
    if parts.is_empty() {
        return format!("{s}s");
    }
    parts.join(" ")
}

fn because(why: Option<&String>) -> String {
    why.map_or_else(String::new, |why| format!(" ({why})"))
}

impl Status {
    /// It as one phrase, at `now`: `armed, 3 runs, last Dec 9 07:30, next in
    /// 5m`.
    pub fn at(&self, now: u64) -> String {
        let mut parts = vec![if self.paused { "paused" } else { "armed" }.to_string()];
        let runs = match self.runs {
            0 => "never fired".into(),
            1 => "1 run".into(),
            runs => format!("{runs} runs"),
        };
        parts.push(match self.last_fired {
            Some(last) => format!("{runs}, last {}", time(last)),
            None => runs,
        });
        if self.running > 0 {
            parts.push("running now".into());
        }
        if self.waiting > 0 {
            parts.push(format!("{} waiting", self.waiting));
        }
        if self.failures > 0 {
            parts.push(format!("{} failed in a row", self.failures));
        }
        if let Some(next) = self.next.filter(|_| !self.paused) {
            parts.push(format!("next in {}", length(next.saturating_sub(now))));
        }
        parts.join(", ")
    }
}

/// A line of a log: when, and what. The rule is not named.
impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", time(self.at), self.what)
    }
}

/// The same, with how often it came.
impl fmt::Display for Logged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.entry.fmt(f)?;
        match self.times {
            0 | 1 => Ok(()),
            times => write!(f, " (x{times})"),
        }
    }
}

/// `run 3, step `build`: failure (exit code 1)`.
impl fmt::Display for What {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Fired { run } => return write!(f, "fired: run {run}"),
            Self::Queued => "waits for the run before it",
            Self::Merged => "made one with the event that waits",
            Self::NoMatch { condition } => {
                return write!(f, "no match: condition {condition} is false");
            }
            Self::StillTrue => "still true, and it fired for that already",
            Self::Unchanged => "nothing changed",
            Self::NothingNew => "no new item",
            Self::Learned { items } => {
                return write!(f, "learned the {items} items that are there already");
            }
            Self::Holding => "true, but not for long enough yet",
            Self::Settling => "waits until no more events come",
            Self::Cooldown => "not fired: cooling down",
            Self::Capped => "not fired: as many runs this hour as it may have",
            Self::Full => "lost: too many events wait already",
            Self::Cycle => "not fired: its own run caused this",
            Self::Paused => "not fired: paused",
            Self::Stopped => "not fired: its time is up",
            Self::ConditionFailed { error } => {
                return write!(f, "a condition cannot be read: {error}");
            }
            Self::SourceFailed { error } => return write!(f, "its trigger failed: {error}"),
            Self::Step {
                run,
                step,
                outcome,
                error,
            } => {
                let why = because(error.as_ref());
                return write!(f, "run {run}, step `{step}`: {outcome}{why}");
            }
            Self::Left {
                run,
                status,
                message,
            } => {
                let how = match status {
                    ExitStatus::Success => "early, as it should",
                    ExitStatus::Warning => "early, with a warning",
                    ExitStatus::Failure => "early: it failed",
                };
                return write!(f, "run {run} stopped {how}{}", because(message.as_ref()));
            }
            Self::Ran { run, conclusion } => return write!(f, "run {run} ended: {conclusion}"),
        })
    }
}

/// What follows the rule's name: `failed three runs in a row`.
impl fmt::Display for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PausedOnErrors { error } => write!(
                f,
                "is paused: its conditions could not be read three times in a row ({error})"
            ),
            Self::SourceFails { error } => write!(
                f,
                "cannot hear its trigger: it failed three times in a row ({error}), and is still tried"
            ),
            Self::Warned { message } => {
                write!(f, "stopped with a warning{}", because(message.as_ref()))
            }
            Self::RunsFail => f.write_str("failed three runs in a row"),
            Self::MayHaveRun { steps } => write!(
                f,
                "was cut off. These steps may have run, and are not run again: {}",
                steps.join(", ")
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_of_time_is_short_and_never_nothing() {
        for (ms, said) in [
            (0, "0s"),
            (1, "1s"),
            (59_000, "59s"),
            (3_660_000, "1h 1m"),
            (2 * 86_400_000, "2d"),
        ] {
            assert_eq!(length(ms), said);
        }
    }
}
