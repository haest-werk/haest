//! An expiry as a key's command writes it: Unix seconds, an RFC 3339 time,
//! a JWT's `exp`. Every one is outside input: the arithmetic is checked, and
//! a time past what the clock holds is no expiry.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;

use crate::key_failure::JsonFault;

/// A number of seconds: finite and not negative.
pub(crate) fn seconds(v: &Value) -> Option<f64> {
    v.as_f64().filter(|s| s.is_finite() && *s >= 0.0)
}

/// `secs` after `from`; None when that is past what the clock holds, which
/// is never, as far as haest knows.
pub(crate) fn after(from: SystemTime, secs: f64) -> Option<SystemTime> {
    from.checked_add(Duration::try_from_secs_f64(secs).ok()?)
}

/// An `expires_at`: Unix seconds or an RFC 3339 time; `Ok(None)` past what
/// the clock holds.
pub(crate) fn instant(v: &Value) -> Result<Option<SystemTime>, JsonFault> {
    match v {
        Value::String(s) => rfc3339(s).map(Some),
        n => seconds(n).map(|secs| after(UNIX_EPOCH, secs)),
    }
    .ok_or(JsonFault::ExpiresAt)
}

/// When a JWT expires: its payload's `exp`. None for a key that is not a JWT
/// (three base64url parts whose first is a JSON header naming its `alg`),
/// that names no expiry, or whose expiry is past what the clock holds.
pub(crate) fn jwt_expiry(key: &str) -> Option<SystemTime> {
    let mut parts = key.split('.');
    let (header, payload, _sig) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let decode = |part: &str| -> Option<Value> {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
    };
    decode(header)?.get("alg")?;
    after(UNIX_EPOCH, seconds(decode(payload)?.get("exp")?)?)
}

/// `2026-12-03T11:00:00Z`, `2026-12-03T18:00:00.25+07:00`: an RFC 3339 time
/// (`T` or a space between date and time, either case) on a date the
/// calendar has. The layout is fixed: `YYYY-MM-DD`, `hh:mm:ss`, digits after
/// a decimal point, a zone of `Z` or `+hh:mm`.
fn rfc3339(s: &str) -> Option<SystemTime> {
    let at = |i: usize, allowed: &[u8]| s.as_bytes().get(i).is_some_and(|b| allowed.contains(b));
    if !(at(4, b"-") && at(7, b"-") && at(10, b"Tt ") && at(13, b":") && at(16, b":")) {
        return None;
    }
    let (y, m, d) = (digits(s, 0, 4)?, digits(s, 5, 2)?, digits(s, 8, 2)?);
    let (h, mi, sec) = (digits(s, 11, 2)?, digits(s, 14, 2)?, digits(s, 17, 2)?);
    let ok =
        (1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d) && h < 24 && mi < 60 && sec < 61;
    if !ok {
        return None;
    }
    let rest = s.get(19..)?;
    let (frac, zone) = match rest.strip_prefix('.') {
        // A decimal point needs a digit after it.
        Some(after) => match after.bytes().take_while(u8::is_ascii_digit).count() {
            0 => return None,
            n => after.split_at(n),
        },
        None => ("", rest),
    };
    let secs = days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + sec - offset(zone)?;
    let whole = Duration::from_secs(secs.unsigned_abs());
    let start = if secs < 0 {
        UNIX_EPOCH.checked_sub(whole)
    } else {
        UNIX_EPOCH.checked_add(whole)
    };
    start?.checked_add(Duration::from_nanos(nanos(frac)))
}

/// The `n` ASCII digits of `s` at byte `at`, as a number.
fn digits(s: &str, at: usize, n: usize) -> Option<i64> {
    let part = s.get(at..at.checked_add(n)?)?;
    part.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| part.parse().ok())?
}

/// A zone's offset east of UTC in seconds: `Z`, or `+hh:mm` / `-hh:mm`.
fn offset(zone: &str) -> Option<i64> {
    if matches!(zone, "Z" | "z") {
        return Some(0);
    }
    let sign = match zone.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    if zone.len() != 6 || zone.as_bytes().get(3) != Some(&b':') {
        return None;
    }
    let (oh, om) = (digits(zone, 1, 2)?, digits(zone, 4, 2)?);
    (oh < 24 && om < 60).then_some(sign * (oh * 3600 + om * 60))
}

/// A fraction of a second's digits as nanoseconds: the first nine count.
fn nanos(frac: &str) -> u64 {
    frac.bytes()
        .chain(std::iter::repeat(b'0'))
        .take(9)
        .fold(0, |n, b| n * 10 + u64::from(b - b'0'))
}

/// How many days month `m` of year `y` has (proleptic Gregorian).
fn days_in(y: i64, m: i64) -> i64 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
