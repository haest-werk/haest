//! What a key's command printed, read: a key, JSON with its expiry, or a
//! JWT that carries its own.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Map, Value};

/// A key's command's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    /// The key.
    pub(crate) key: String,
    /// When it stops working; None = never, as far as haest knows.
    pub(crate) expires_at: Option<SystemTime>,
    /// The command that renews it; None = the one that printed it.
    pub(crate) renew: Option<String>,
}

/// The only version of the JSON answer there is.
const VERSION: u64 = 1;

/// `printed`, read: a JSON object (`{"key", "expires_at" | "expires_in",
/// "renew_command", "version": 1}`), else the key itself, whose expiry is a
/// JWT's `exp` when it is one. `now` dates an `expires_in` and refuses a key
/// that expired already. A refusal names `var` and never quotes `printed`:
/// that may be a key.
pub(crate) fn read(var: &str, printed: &str, now: SystemTime) -> Result<Answer, String> {
    let printed = printed.trim();
    if printed.is_empty() {
        return Err(format!("{var}: its command printed nothing"));
    }
    let answer = if printed.starts_with('{') {
        json(printed, now).map_err(|why| format!("{var}: its command printed JSON {why}"))?
    } else {
        Answer {
            key: printed.to_string(),
            expires_at: jwt_expiry(printed),
            renew: None,
        }
    };
    match answer.expires_at {
        Some(t) if t <= now => Err(format!(
            "{var}: its command printed a key that expired already ({}s ago)",
            now.duration_since(t).unwrap_or_default().as_secs()
        )),
        _ => Ok(answer),
    }
}

/// The JSON answer, or what is wrong with it (finishing "printed JSON ...").
fn json(printed: &str, now: SystemTime) -> Result<Answer, String> {
    let value: Value =
        serde_json::from_str(printed).map_err(|e| format!("haest cannot read ({e})"))?;
    let fields = value.as_object().ok_or("that is not an object")?;
    if fields
        .get("version")
        .is_some_and(|v| v.as_u64() != Some(VERSION))
    {
        return Err(format!(
            "of a version haest does not know (it reads {VERSION})"
        ));
    }
    let key = non_empty(fields, "key")?.ok_or("with no \"key\" string")?;
    let renew = non_empty(fields, "renew_command")?;
    let expires_at = match (fields.get("expires_at"), fields.get("expires_in")) {
        (Some(_), Some(_)) => return Err("with both expires_at and expires_in".into()),
        (Some(at), None) => Some(
            instant(at).ok_or("whose expires_at is neither Unix seconds nor an RFC 3339 time")?,
        ),
        (None, Some(after)) => {
            let secs = after.as_f64().filter(|s| s.is_finite() && *s >= 0.0);
            let secs = secs.ok_or("whose expires_in is not a number of seconds")?;
            Some(now + Duration::from_secs_f64(secs))
        }
        (None, None) => None,
    };
    Ok(Answer {
        key,
        expires_at,
        renew,
    })
}

/// The string `name` holds: None when it is not there, an error when it is
/// there but empty or not a string.
fn non_empty(fields: &Map<String, Value>, name: &str) -> Result<Option<String>, String> {
    match fields.get(name) {
        None => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
        Some(_) => Err(format!(
            "whose \"{name}\" is not a string with something in it"
        )),
    }
}

/// An `expires_at`: Unix seconds, or an RFC 3339 time.
fn instant(v: &Value) -> Option<SystemTime> {
    match v {
        Value::Number(n) => {
            let secs = n.as_f64().filter(|s| s.is_finite() && *s >= 0.0)?;
            Some(UNIX_EPOCH + Duration::from_secs_f64(secs))
        }
        Value::String(s) => rfc3339(s),
        _ => None,
    }
}

/// When a JWT expires: its payload's `exp`. None for a key that is not a JWT
/// (three base64url parts whose first is a JSON header naming its `alg`) or
/// that names no expiry.
fn jwt_expiry(key: &str) -> Option<SystemTime> {
    let mut parts = key.split('.');
    let (header, payload, _sig) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let decode = |part: &str| -> Option<Value> {
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
    };
    decode(header)?.get("alg")?;
    let exp = decode(payload)?.get("exp")?.as_f64()?;
    (exp.is_finite() && exp >= 0.0).then(|| UNIX_EPOCH + Duration::from_secs_f64(exp))
}

/// `2026-12-03T11:00:00Z`, `2026-12-03T18:00:00.25+07:00`: an RFC 3339 time
/// (`T` or a space between date and time, either case).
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
    let ok = (1..=12).contains(&m) && (1..=31).contains(&d) && h < 24 && mi < 60 && sec < 61;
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
    Some(UNIX_EPOCH + Duration::new(u64::try_from(secs).ok()?, nanos))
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

#[cfg(test)]
#[path = "key_answer_tests.rs"]
mod tests;
