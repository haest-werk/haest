//! Whose wall clock a time of day is read on.

use chrono::{FixedOffset, Local, Offset as _, Utc};

use crate::Cron;

/// The wall clock a schedule is read on, daylight saving included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone(Clock);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clock {
    Local,
    Fixed(FixedOffset),
    #[cfg(feature = "rules")]
    Named(chrono_tz::Tz),
}

/// The machine's own.
impl Default for Zone {
    fn default() -> Self {
        Self::local()
    }
}

impl Zone {
    /// The machine's time zone.
    pub fn local() -> Self {
        Self(Clock::Local)
    }

    /// Coordinated universal time.
    pub fn utc() -> Self {
        Self(Clock::Fixed(Utc.fix()))
    }

    /// A clock always `seconds` ahead of UTC (behind it when negative); None
    /// for a day or more.
    pub fn fixed(seconds: i32) -> Option<Self> {
        FixedOffset::east_opt(seconds).map(|offset| Self(Clock::Fixed(offset)))
    }

    /// The zone an IANA name stands for (`Europe/Stockholm`); None when
    /// there is no such zone.
    #[cfg(feature = "rules")]
    pub fn named(name: &str) -> Option<Self> {
        name.parse().ok().map(|zone| Self(Clock::Named(zone)))
    }

    pub(crate) fn next(self, cron: &Cron, after: u64) -> Option<u64> {
        match self.0 {
            Clock::Local => cron.next_in(after, &Local),
            Clock::Fixed(offset) => cron.next_in(after, &offset),
            #[cfg(feature = "rules")]
            Clock::Named(zone) => cron.next_in(after, &zone),
        }
    }

    /// When its clock shows `wall`, in ms since the epoch: the first time
    /// when it does twice, None when it never does.
    #[cfg(feature = "rules")]
    pub(crate) fn point(self, wall: chrono::NaiveDateTime) -> Option<i64> {
        use chrono::TimeZone as _;
        match self.0 {
            Clock::Local => Local
                .from_local_datetime(&wall)
                .earliest()
                .map(|t| t.timestamp_millis()),
            Clock::Fixed(offset) => {
                (offset.from_local_datetime(&wall).earliest()).map(|t| t.timestamp_millis())
            }
            Clock::Named(zone) => zone
                .from_local_datetime(&wall)
                .earliest()
                .map(|t| t.timestamp_millis()),
        }
    }
}
