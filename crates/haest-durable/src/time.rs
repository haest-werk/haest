//! An RFC 3339 time read as ms since the Unix epoch, without a date crate,
//! and a span said in words.

/// `text` as ms since the Unix epoch: `2026-12-01T09:30:00Z`, with
/// optional seconds and a fraction, and `Z` or an offset (`+02:00`). None
/// when it is not one, or is before the epoch.
pub(crate) fn parse_rfc3339(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_at_checked(10)?;
    let rest = rest.strip_prefix(['T', 't', ' '])?;
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (clock, offset_secs) = split_zone(rest)?;
    let mut hms = clock.split(':');
    let h: i64 = hms.next()?.parse().ok()?;
    let min: i64 = hms.next()?.parse().ok()?;
    let (s, ms) = match hms.next() {
        Some(sec) => seconds(sec)?,
        None => (0, 0),
    };
    if hms.next().is_some() || h > 23 || min > 59 || s > 60 {
        return None;
    }
    let secs = days_from_civil(y, m, d) * 86_400 + h * 3600 + min * 60 + s - offset_secs;
    u64::try_from(secs * 1000 + ms).ok()
}

/// `HH:MM[:SS[.fff]]` and the zone's offset from UTC in seconds.
fn split_zone(rest: &str) -> Option<(&str, i64)> {
    if let Some(clock) = rest.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    let at = rest.rfind(['+', '-'])?;
    let (clock, zone) = rest.split_at(at);
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let (zh, zm) = zone[1..].split_once(':')?;
    let (zh, zm): (i64, i64) = (zh.parse().ok()?, zm.parse().ok()?);
    Some((clock, sign * (zh * 3600 + zm * 60)))
}

/// `SS[.fff]` as whole seconds and ms.
fn seconds(text: &str) -> Option<(i64, i64)> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    let ms = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some((whole.parse().ok()?, ms))
}

/// (year, month, day) -> days since 1970-01-01, proleptic Gregorian
/// (H. Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from((m + 9) % 12);
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A span of `ms` in a word or two: `18 s`, `5 min`, `2 h 10 min`, `3 d`.
pub(crate) fn span(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s.div_ceil(60)),
        3600..86_400 => match s % 3600 / 60 {
            0 => format!("{} h", s / 3600),
            m => format!("{} h {m} min", s / 3600),
        },
        _ => format!("{} d", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use haest_core::session::iso_utc;

    use super::*;

    #[test]
    fn reads_what_iso_utc_writes_and_the_usual_forms() {
        for ms in [0, 1_709_211_909_007, 1_796_060_222_000] {
            assert_eq!(parse_rfc3339(&iso_utc(ms)), Some(ms));
        }
        let at = parse_rfc3339("2026-12-01T09:30:00Z").unwrap();
        assert_eq!(iso_utc(at), "2026-12-01T09:30:00.000Z");
        assert_eq!(parse_rfc3339("2026-12-01T11:30+02:00"), Some(at));
        assert_eq!(parse_rfc3339("2026-12-01 04:30:00-05:00"), Some(at));
    }

    #[test]
    fn refuses_what_is_not_a_time() {
        for bad in [
            "",
            "tomorrow",
            "2026-13-01T00:00Z",
            "2026-12-01",
            "2026-12-01T25:00Z",
            "1969-12-31T23:59:59Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn says_a_span_in_words() {
        assert_eq!(span(18_000), "18 s");
        assert_eq!(span(300_000), "5 min");
        assert_eq!(span(7_800_000), "2 h 10 min");
        assert_eq!(span(3 * 86_400_000), "3 d");
    }
}
