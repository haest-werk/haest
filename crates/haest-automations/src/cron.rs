//! A 5-field cron expression, `minute hour day-of-month month day-of-week`,
//! and its next match on a wall clock.
//!
//! Each field is a list (`1,15`) of `*`, a number, a range (`1-5`) or a
//! name (`jan`, `mon`), each with an optional step (`*/15`, `1-30/2`, `5/10`
//! for 5 to the end in steps of 10). The day of the week runs 0-7, Sunday
//! both 0 and 7. Day of month and day of week as Vixie cron reads them: when
//! both are restricted (neither starts with `*`), a day that matches either
//! matches; otherwise a day must match both.

use chrono::{Datelike, Duration, LocalResult, NaiveDateTime, TimeZone, Timelike};

use crate::Zone;

/// One field's name and its bounds, in the order the expression gives them.
const FIELDS: [(&str, u8, u8); 5] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day of month", 1, 31),
    ("month", 1, 12),
    ("day of week", 0, 7),
];

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// How far ahead a match is looked for: past every leap day, the one round
/// 2100 too, so an expression with no match in it has none (`0 0 30 2 *`).
const SEARCH_DAYS: i64 = 8 * 366;

/// A cron expression: `minute hour day-of-month month day-of-week`, each a
/// list of `*`, numbers, ranges and names (`jan`, `mon`), with steps
/// (`*/15`). When the day of the month and the day of the week are both
/// restricted, a day that matches either matches.
///
/// # Examples
///
/// ```
/// use haest_automations::{Cron, CronError, Zone};
///
/// # fn main() -> Result<(), CronError> {
/// let weekdays = Cron::parse("0 9 * * 1-5")?;
/// // Friday 2026-12-18 09:00 UTC, in ms since the epoch: Monday is next.
/// let friday = 1_797_584_400_000;
/// let day = 24 * 60 * 60 * 1000;
/// assert_eq!(weekdays.next_after(friday, Zone::utc()), Some(friday + 3 * day));
/// # Ok(())
/// # }
/// ```
// Each field is the set of values it matches, one bit per value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    /// The expression as given, its fields one space apart.
    text: String,
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    /// Sunday is bit 0 (a 7 is read as 0).
    weekdays: u64,
    /// The day-of-month field starts with `*`.
    days_any: bool,
    /// The day-of-week field starts with `*`.
    weekdays_any: bool,
}

/// Why a text is no cron expression.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CronError {
    /// It has not five fields.
    #[error(
        "`{given}` has {count} field(s); a cron expression has 5: minute hour day-of-month month day-of-week (`*/5 * * * *`, `0 9 * * 1-5`)"
    )]
    #[non_exhaustive]
    FieldCount {
        /// The text.
        given: String,
        /// How many fields it has.
        count: usize,
    },
    /// One of its fields does not read.
    #[error("{field} field `{given}`: {problem}")]
    #[non_exhaustive]
    Field {
        /// Which: `minute`, `hour`, `day of month`, `month` or `day of week`.
        field: &'static str,
        /// The field as given.
        given: String,
        /// What is wrong with it.
        problem: String,
    },
}

impl std::str::FromStr for Cron {
    type Err = CronError;

    fn from_str(text: &str) -> Result<Self, CronError> {
        Self::parse(text)
    }
}

impl Cron {
    /// `text` read as a 5-field expression; [`str::parse`] does the same.
    ///
    /// # Errors
    ///
    /// It has another number of fields, or one of them does not read.
    pub fn parse(text: &str) -> Result<Self, CronError> {
        let given: Vec<&str> = text.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = given[..] else {
            return Err(CronError::FieldCount {
                given: text.trim().to_string(),
                count: given.len(),
            });
        };
        let weekdays = field(weekday, 4)?;
        // Sunday is 0 and 7: 7 folds onto 0.
        let weekdays = (weekdays | weekdays >> 7) & 0x7f;
        Ok(Self {
            text: given.join(" "),
            minutes: field(minute, 0)?,
            hours: field(hour, 1)?,
            days: field(day, 2)?,
            months: field(month, 3)?,
            weekdays,
            days_any: day.starts_with('*'),
            weekdays_any: weekday.starts_with('*'),
        })
    }

    /// The expression, its fields one space apart.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The first minute after `after` (ms since the epoch) that matches,
    /// read on `zone`'s wall clock, in ms since the epoch; None when no
    /// minute in the next 8 years does. A wall-clock time a daylight-saving
    /// change skips is skipped; one it repeats matches once, the first time.
    pub fn next_after(&self, after: u64, zone: Zone) -> Option<u64> {
        zone.next(self, after)
    }

    /// [`next_after`](Self::next_after) on any clock chrono knows.
    pub(crate) fn next_in<Z: TimeZone>(&self, after: u64, zone: &Z) -> Option<u64> {
        let after_at = zone
            .timestamp_millis_opt(i64::try_from(after).ok()?)
            .single()?;
        let start = (after_at.naive_local().with_second(0)?.with_nanosecond(0)?)
            .checked_add_signed(Duration::minutes(1))?;
        // Room for the steps past it below too.
        start.checked_add_signed(Duration::days(SEARCH_DAYS + 366))?;
        let end = start + Duration::days(SEARCH_DAYS);
        let mut at = start;
        while at <= end {
            if !has(self.months, at.month()) {
                at = first_of_next_month(at)?;
            } else if !self.day_matches(at) {
                at = (at.date() + Duration::days(1)).and_hms_opt(0, 0, 0)?;
            } else if !has(self.hours, at.hour()) {
                at = at.with_minute(0)? + Duration::hours(1);
            } else if !has(self.minutes, at.minute()) {
                at += Duration::minutes(1);
            } else {
                let found = match zone.from_local_datetime(&at) {
                    LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => {
                        u64::try_from(t.timestamp_millis()).ok()
                    }
                    LocalResult::None => None,
                };
                match found {
                    Some(ms) if ms > after => return Some(ms),
                    _ => at += Duration::minutes(1),
                }
            }
        }
        None
    }

    fn day_matches(&self, at: NaiveDateTime) -> bool {
        let day = has(self.days, at.day());
        let weekday = has(self.weekdays, at.weekday().num_days_from_sunday());
        if self.days_any || self.weekdays_any {
            day && weekday
        } else {
            day || weekday
        }
    }
}

fn has(set: u64, value: u32) -> bool {
    value < 64 && set & (1 << value) != 0
}

fn first_of_next_month(at: NaiveDateTime) -> Option<NaiveDateTime> {
    let (year, month) = if at.month() == 12 {
        (at.year() + 1, 1)
    } else {
        (at.year(), at.month() + 1)
    };
    chrono::NaiveDate::from_ymd_opt(year, month, 1)?.and_hms_opt(0, 0, 0)
}

/// Field number `at` (0 minute .. 4 day of week) read as the set of values
/// it matches.
fn field(text: &str, at: usize) -> Result<u64, CronError> {
    let (name, min, max) = FIELDS[at];
    let refused = |why: &str| CronError::Field {
        field: name,
        given: text.to_string(),
        problem: why.to_string(),
    };
    let mut set = 0u64;
    for item in text.split(',') {
        let (base, step) = match item.split_once('/') {
            Some((base, step)) => {
                let digits = !step.is_empty() && step.bytes().all(|b| b.is_ascii_digit());
                let step: u8 = digits
                    .then(|| step.parse().ok())
                    .flatten()
                    .filter(|s| *s > 0)
                    .ok_or_else(|| {
                        refused(&format!("`{step}` is no step (a whole number from 1)"))
                    })?;
                (base, Some(step))
            }
            None => (item, None),
        };
        let (from, to) = if base == "*" {
            (min, max)
        } else if let Some((a, b)) = base.split_once('-') {
            (value(a, at, &refused)?, value(b, at, &refused)?)
        } else {
            let one = value(base, at, &refused)?;
            // `5/10`: from 5 to the end, in steps of 10.
            (one, if step.is_some() { max } else { one })
        };
        if from > to {
            return Err(refused(&format!("the range `{base}` runs backwards")));
        }
        let step = usize::from(step.unwrap_or(1));
        for v in (from..=to).step_by(step) {
            set |= 1 << v;
        }
    }
    Ok(set)
}

/// One value of field `at`: a number in its bounds, or a month's or a
/// weekday's name.
fn value(text: &str, at: usize, refused: &dyn Fn(&str) -> CronError) -> Result<u8, CronError> {
    let (_, min, max) = FIELDS[at];
    let named = |names: &[&str], first: usize| {
        let lower = text.to_ascii_lowercase();
        (names.iter().position(|n| *n == lower)).and_then(|i| u8::try_from(i + first).ok())
    };
    let n = match at {
        3 => named(&MONTHS, 1),
        4 => named(&WEEKDAYS, 0),
        _ => None,
    }
    .or_else(|| {
        // Digits alone: `+5` is no cron value.
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    })
    .ok_or_else(|| refused(&format!("`{text}` is no {}", FIELDS[at].0)))?;
    if !(min..=max).contains(&n) {
        return Err(refused(&format!("{n} is out of {min}-{max}")));
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, NaiveDate};

    use super::*;

    /// ms since the epoch of a UTC wall-clock time.
    fn utc(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> u64 {
        let t = NaiveDate::from_ymd_opt(y, mo, d)
            .unwrap()
            .and_hms_opt(h, mi, 0)
            .unwrap();
        u64::try_from(t.and_utc().timestamp_millis()).unwrap()
    }

    fn next(expr: &str, after: u64) -> Option<u64> {
        Cron::parse(expr).unwrap().next_after(after, Zone::utc())
    }

    #[test]
    fn everyday_expressions_match_where_they_say() {
        // Thu 2026-12-17 10:33 UTC.
        let now = utc(2026, 12, 17, 10, 33);
        assert_eq!(next("*/5 * * * *", now), Some(utc(2026, 12, 17, 10, 35)));
        assert_eq!(next("0 * * * *", now), Some(utc(2026, 12, 17, 11, 0)));
        assert_eq!(next("7 * * * *", now), Some(utc(2026, 12, 17, 11, 7)));
        assert_eq!(next("57 8 * * *", now), Some(utc(2026, 12, 18, 8, 57)));
        // Weekdays at 9: Friday, then Monday after the weekend.
        let fri = next("0 9 * * 1-5", now).unwrap();
        assert_eq!(fri, utc(2026, 12, 18, 9, 0));
        assert_eq!(next("0 9 * * 1-5", fri), Some(utc(2026, 12, 21, 9, 0)));
        // A one-shot pinned to a date: Feb 28 at 14:30.
        assert_eq!(next("30 14 28 2 *", now), Some(utc(2027, 2, 28, 14, 30)));
    }

    #[test]
    fn the_next_match_is_strictly_after_and_on_a_whole_minute() {
        let at = utc(2026, 12, 17, 10, 35);
        assert_eq!(next("35 10 * * *", at), Some(utc(2026, 12, 18, 10, 35)));
        assert_eq!(next("* * * * *", at + 30_000), Some(at + 60_000));
    }

    #[test]
    fn lists_ranges_steps_and_names_read_as_cron_reads_them() {
        let now = utc(2026, 12, 17, 10, 33);
        assert_eq!(next("10,40 * * * *", now), Some(utc(2026, 12, 17, 10, 40)));
        assert_eq!(next("1-30/10 * * * *", now), Some(utc(2026, 12, 17, 11, 1)));
        assert_eq!(next("50/5 * * * *", now), Some(utc(2026, 12, 17, 10, 50)));
        assert_eq!(next("0 0 1 JAN *", now), Some(utc(2027, 1, 1, 0, 0)));
        assert_eq!(next("0 0 * * sun", now), Some(utc(2026, 12, 20, 0, 0)));
        assert_eq!(
            next("0 0 * * 7", now),
            next("0 0 * * 0", now),
            "7 is Sunday"
        );
    }

    /// Day of month OR day of week when both are restricted; AND when one
    /// is `*`.
    #[test]
    fn day_of_month_and_day_of_week_follow_vixie_cron() {
        let now = utc(2026, 12, 17, 10, 33);
        // The 25th or any Monday: Monday the 21st comes first.
        assert_eq!(next("0 0 25 * 1", now), Some(utc(2026, 12, 21, 0, 0)));
        // An odd day of the month that is a Friday: a star day field ANDs
        // (the 18th is a Friday, but even).
        assert_eq!(next("0 0 */2 * 5", now), Some(utc(2026, 12, 25, 0, 0)));
    }

    #[test]
    fn an_expression_that_never_matches_has_no_next_run() {
        assert_eq!(next("0 0 30 2 *", utc(2026, 12, 17, 0, 0)), None);
        // Feb 29 comes, if only in a leap year.
        assert_eq!(
            next("0 0 29 2 *", utc(2026, 12, 17, 0, 0)),
            Some(utc(2028, 2, 29, 0, 0))
        );
    }

    #[test]
    fn local_time_is_the_zones_wall_clock() {
        // 09:00 at UTC+7 is 02:00 UTC.
        let zone = Zone::fixed(7 * 3600).unwrap();
        let cron = Cron::parse("0 9 * * *").unwrap();
        let now = utc(2026, 12, 17, 3, 0);
        assert_eq!(cron.next_after(now, zone), Some(utc(2026, 12, 18, 2, 0)));
    }

    /// Central European time in 2026: UTC+1, UTC+2 from Mar 29 01:00 UTC
    /// (local 02:00-03:00 is skipped) to Oct 25 01:00 UTC (local 02:00-03:00
    /// comes twice).
    #[derive(Debug, Clone, Copy)]
    struct Cet;

    impl Cet {
        fn summer_utc(at: NaiveDateTime) -> bool {
            let start = NaiveDate::from_ymd_opt(2026, 3, 29)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap();
            let end = NaiveDate::from_ymd_opt(2026, 10, 25)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap();
            (start..end).contains(&at)
        }

        fn offset(summer: bool) -> FixedOffset {
            FixedOffset::east_opt(if summer { 7200 } else { 3600 }).unwrap()
        }
    }

    impl TimeZone for Cet {
        type Offset = FixedOffset;

        fn from_offset(_: &FixedOffset) -> Self {
            Cet
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
            self.offset_from_local_datetime(&local.and_hms_opt(0, 0, 0).unwrap())
        }

        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
            let fits = |summer: bool| {
                let offset = Self::offset(summer);
                let utc = *local - Duration::seconds(i64::from(offset.local_minus_utc()));
                (Self::summer_utc(utc) == summer).then_some(offset)
            };
            match (fits(false), fits(true)) {
                (Some(winter), Some(summer)) => LocalResult::Ambiguous(summer, winter),
                (Some(one), None) | (None, Some(one)) => LocalResult::Single(one),
                (None, None) => LocalResult::None,
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&utc.and_hms_opt(0, 0, 0).unwrap())
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            Self::offset(Self::summer_utc(*utc))
        }
    }

    #[test]
    fn a_time_daylight_saving_skips_is_skipped_and_one_it_repeats_runs_once() {
        // 02:30 local does not exist on Mar 29: the next is Mar 30's.
        let cron = Cron::parse("30 2 * * *").unwrap();
        let before = utc(2026, 3, 28, 12, 0);
        assert_eq!(cron.next_in(before, &Cet), Some(utc(2026, 3, 30, 0, 30)));
        // 02:30 local comes twice on Oct 25 (00:30 and 01:30 UTC): once.
        let first = cron.next_in(utc(2026, 10, 24, 12, 0), &Cet).unwrap();
        assert_eq!(first, utc(2026, 10, 25, 0, 30));
        assert_eq!(cron.next_in(first, &Cet), Some(utc(2026, 10, 26, 1, 30)));
        // In the repeated hour, a wall-clock time that already came once
        // does not come again: from 02:00 the second time, 02:30 is past.
        let half = Cron::parse("*/30 * * * *").unwrap();
        let in_repeat = utc(2026, 10, 25, 1, 0);
        assert_eq!(half.next_in(in_repeat, &Cet), Some(utc(2026, 10, 25, 2, 0)));
    }

    #[test]
    fn what_is_no_expression_is_refused_with_the_field_that_is_wrong() {
        assert!(matches!(
            Cron::parse("* * * *"),
            Err(CronError::FieldCount { count: 4, .. })
        ));
        for (expr, wrong) in [
            ("60 * * * *", "minute"),
            ("* 24 * * *", "hour"),
            ("* * 0 * *", "day of month"),
            ("* * * 13 *", "month"),
            ("* * * * 8", "day of week"),
            ("*/0 * * * *", "minute"),
            ("5-1 * * * *", "minute"),
            ("x * * * *", "minute"),
            ("+5 * * * *", "minute"),
            ("*/+5 * * * *", "minute"),
            ("1,,2 * * * *", "minute"),
        ] {
            let Err(CronError::Field { field, .. }) = Cron::parse(expr) else {
                panic!("{expr} was read")
            };
            assert_eq!(field, wrong, "{expr}");
        }
        assert_eq!(
            Cron::parse("  */5  *  * * *").unwrap().text(),
            "*/5 * * * *"
        );
    }

    /// A time past what the calendar holds has no next match, and no panic.
    #[test]
    fn the_end_of_time_is_no_crash() {
        let daily = Cron::parse("0 0 * * *").unwrap();
        for after in [
            u64::MAX,
            i64::MAX as u64,
            8_210_266_876_799_000,
            8_210_000_000_000_000,
        ] {
            assert_eq!(daily.next_after(after, Zone::utc()), None, "{after}");
        }
    }
}
