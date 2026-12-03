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
/// calendar has.
fn rfc3339(s: &str) -> Option<SystemTime> {
    let num = |part: &str| {
        part.parse::<i64>()
            .ok()
            .filter(|_| part.bytes().all(|b| b.is_ascii_digit()))
    };
    let (date, rest) = (s.get(..10)?, s.get(10..)?);
    let sep = rest.chars().next()?;
    if !matches!(sep, 'T' | 't' | ' ') {
        return None;
    }
    let mut ymd = date.split('-');
    let (y, m, d) = (num(ymd.next()?)?, num(ymd.next()?)?, num(ymd.next()?)?);
    let time = rest.get(1..)?;
    let zone_at = time.find(['Z', 'z', '+', '-'])?;
    let (clock, zone) = time.split_at(zone_at);
    let (hms, frac) = clock.split_once('.').unwrap_or((clock, ""));
    let mut hms = hms.split(':');
    let (h, mi, sec) = (num(hms.next()?)?, num(hms.next()?)?, num(hms.next()?)?);
    let ok =
        (1..=12).contains(&m) && (1..=days_in(y, m)).contains(&d) && h < 24 && mi < 60 && sec < 61;
    if !ok
        || ymd.next().is_some()
        || hms.next().is_some()
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let offset = match zone {
        "Z" | "z" => 0,
        _ => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let (oh, om) = zone.get(1..)?.split_once(':')?;
            let (oh, om) = (num(oh)?, num(om)?);
            if oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
    };
    let secs = days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + sec - offset;
    let nanos = format!("{frac:0<9}")
        .get(..9)
        .and_then(|n| n.parse::<u32>().ok())?;
    UNIX_EPOCH.checked_add(Duration::new(u64::try_from(secs).ok()?, nanos))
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
