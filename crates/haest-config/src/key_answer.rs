//! What a key's command printed, read: a key, JSON with its expiry, or a
//! JWT that carries its own.

use std::{ops::Range, time::SystemTime};

use serde_json::{Map, Value};

use crate::{
    key_failure::{JsonFault, KeyFailure},
    key_time::{after, instant, jwt_expiry, seconds},
};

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
pub(crate) const VERSION: u64 = 1;

/// `printed`, read: a JSON object (`{"key", "expires_at" | "expires_in",
/// "renew_command", "version": 1}`), else the key itself, whose expiry is a
/// JWT's `exp` when it is one. `ran` is when the command ran, on the wall
/// clock: an `expires_in` counts from its start (the key was made no
/// earlier), and a key that expired by its end is refused.
pub(crate) fn read(printed: &str, ran: Range<SystemTime>) -> Result<Answer, KeyFailure> {
    let printed = printed.trim();
    if printed.is_empty() {
        return Err(KeyFailure::Empty);
    }
    let answer = if printed.starts_with('{') {
        json(printed, ran.start).map_err(KeyFailure::Json)?
    } else {
        Answer {
            key: printed.to_string(),
            expires_at: jwt_expiry(printed),
            renew: None,
        }
    };
    match answer.expires_at {
        Some(t) if t <= ran.end => Err(KeyFailure::ExpiredAlready(
            ran.end.duration_since(t).unwrap_or_default(),
        )),
        _ => Ok(answer),
    }
}

/// The JSON answer, or what is wrong with it.
fn json(printed: &str, now: SystemTime) -> Result<Answer, JsonFault> {
    let fields: Map<String, Value> =
        serde_json::from_str(printed).map_err(|e| JsonFault::Unreadable(e.to_string()))?;
    if fields
        .get("version")
        .is_some_and(|v| v.as_u64() != Some(VERSION))
    {
        return Err(JsonFault::Version);
    }
    let key = text(&fields, "key")?.ok_or(JsonFault::NoKey)?;
    let renew = text(&fields, "renew_command")?;
    let expires_at = match (fields.get("expires_at"), fields.get("expires_in")) {
        (Some(_), Some(_)) => return Err(JsonFault::BothExpiries),
        (Some(at), None) => instant(at)?,
        (None, Some(secs)) => after(now, seconds(secs).ok_or(JsonFault::ExpiresIn)?),
        (None, None) => None,
    };
    Ok(Answer {
        key,
        expires_at,
        renew,
    })
}

/// The string `name` holds, trimmed: None when it is not there, an error
/// when it is there but empty or not a string.
fn text(fields: &Map<String, Value>, name: &'static str) -> Result<Option<String>, JsonFault> {
    match fields.get(name) {
        None => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
        Some(_) => Err(JsonFault::NotText(name)),
    }
}

#[cfg(test)]
#[path = "key_answer_tests.rs"]
mod tests;
