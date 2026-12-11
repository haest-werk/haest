//! The unit strings `[timeouts]` and `[limits]` are written in: a duration
//! (`"500ms"`, `"30s"`, `"10m"`, `"1.5h"`) and a size of memory (`"64MiB"`,
//! `"1GiB"`, `"500MB"`). A number alone is refused: `30` could be seconds
//! or minutes, and the setting would quietly be the other.
//!
//! Each reads by decimal arithmetic, never through a float, and writes back
//! in the largest unit that holds it whole (`"90m"` for `"1.5h"`), so what is
//! written reads back the same.

use std::{fmt, time::Duration};

use serde::{
    Deserializer,
    de::{self, Visitor},
};

/// A duration's units, largest first, each in nanoseconds.
const TIME: [(&str, u128); 4] = [
    ("h", 3_600_000_000_000),
    ("m", 60_000_000_000),
    ("s", 1_000_000_000),
    ("ms", 1_000_000),
];

/// The duration units as a refusal lists them.
const TIME_UNITS: &str = "ms, s, m or h";

/// A size's units, largest first, each in bytes. Read in any case
/// (`"64mib"`); written as here.
const SIZE: [(&str, u128); 7] = [
    ("GiB", 1 << 30),
    ("GB", 1_000_000_000),
    ("MiB", 1 << 20),
    ("MB", 1_000_000),
    ("KiB", 1 << 10),
    ("KB", 1_000),
    ("B", 1),
];

/// The size units as a refusal lists them.
const SIZE_UNITS: &str = "B, KB, MB, GB, KiB, MiB or GiB";

/// The least memory a JavaScript engine is given: below it QuickJS cannot
/// start, and every run would fail as out of memory.
pub(crate) const MIN_MEMORY: usize = 1 << 20;

/// `text`'s number and unit: `"1.5h"` is 15 tenths of an hour, read as
/// that many of `scale` (the unit's size, from `units`), truncated to a
/// whole one. None when it is no number followed by one of `units`, or too
/// big for a u128.
fn amount(text: &str, units: &[(&str, u128)], any_case: bool) -> Option<u128> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (number, unit) = (&text[..end], text[end..].trim_start());
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits_only = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !digits_only(fraction) || (number.contains('.') && fraction.is_empty()) {
        return None;
    }
    let (_, scale) = units.iter().find(|(name, _)| {
        if any_case {
            name.eq_ignore_ascii_case(unit)
        } else {
            *name == unit
        }
    })?;
    let places = u32::try_from(fraction.len()).ok()?;
    let digits: u128 = format!("{whole}{fraction}").parse().ok()?;
    digits
        .checked_mul(*scale)?
        .checked_div(10u128.checked_pow(places)?)
}

/// `n` in the largest of `units` that holds it whole, or in the smallest
/// with a fraction when none does.
fn written(n: u128, units: &[(&str, u128)]) -> String {
    if let Some((name, scale)) = units.iter().find(|(_, scale)| n.is_multiple_of(*scale)) {
        return format!("{}{name}", n / scale);
    }
    let (name, scale) = units[units.len() - 1];
    let fraction = format!("{:0width$}", n % scale, width = scale.ilog10() as usize);
    format!("{}.{}{name}", n / scale, fraction.trim_end_matches('0'))
}

/// `text` as a duration above 0: a number and its unit (`"30s"`, `"1.5h"`).
pub(crate) fn duration(text: &str) -> Result<Duration, String> {
    let Some(nanos) = amount(text, &TIME, false) else {
        return Err(format!(
            "{text:?} is no duration: a number and its unit, like \"30s\", \"10m\" or \"1.5h\" ({TIME_UNITS})"
        ));
    };
    if nanos == 0 {
        return Err(format!("{text:?} is no time: a timeout is above 0"));
    }
    let secs = u64::try_from(nanos / 1_000_000_000)
        .map_err(|_too_big| format!("{text:?} is too long for a duration"))?;
    // Below a billion: the cast keeps it.
    Ok(Duration::new(secs, (nanos % 1_000_000_000) as u32))
}

/// `d` as its unit string: `"10m"`, `"30s"`, `"1.5ms"`.
pub(crate) fn duration_text(d: Duration) -> String {
    written(d.as_nanos(), &TIME)
}

/// `text` as memory for a JavaScript engine, [`MIN_MEMORY`] or more: a
/// number and its unit (`"64MiB"`, `"1GiB"`).
pub(crate) fn memory(text: &str) -> Result<usize, String> {
    let Some(bytes) = amount(text, &SIZE, true) else {
        return Err(format!(
            "{text:?} is no size: a number and its unit, like \"64MiB\" or \"1GiB\" ({SIZE_UNITS})"
        ));
    };
    let bytes = usize::try_from(bytes)
        .map_err(|_too_big| format!("{text:?} is more than this machine addresses"))?;
    if bytes < MIN_MEMORY {
        return Err(format!(
            "{text:?} is too little: a JavaScript engine needs 1MiB at least"
        ));
    }
    Ok(bytes)
}

/// `bytes` as its unit string: `"64MiB"`, `"500MB"`.
pub(crate) fn memory_text(bytes: usize) -> String {
    written(bytes as u128, &SIZE)
}

/// What a unit string reads as, for serde: its parser, and what a refusal
/// of a bare number says.
struct UnitString<T> {
    parse: fn(&str) -> Result<T, String>,
    /// "a duration", "a size".
    what: &'static str,
    /// Two examples, `"30s" or "10m"`.
    like: &'static str,
}

impl<T> Visitor<'_> for UnitString<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} as text with its unit, like {}", self.what, self.like)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        (self.parse)(text).map_err(E::custom)
    }

    fn visit_u64<E: de::Error>(self, n: u64) -> Result<T, E> {
        Err(self.bare(n))
    }

    fn visit_i64<E: de::Error>(self, n: i64) -> Result<T, E> {
        Err(self.bare(n))
    }

    fn visit_f64<E: de::Error>(self, n: f64) -> Result<T, E> {
        Err(self.bare(n))
    }
}

impl<T> UnitString<T> {
    /// A number with no unit is refused, saying how it is written.
    fn bare<E: de::Error>(&self, n: impl fmt::Display) -> E {
        E::custom(format_args!(
            "{n} has no unit: {} is written as text with its unit, like {}",
            self.what, self.like
        ))
    }
}

/// [`duration`] for serde: `"30s"`; a bare number is refused.
pub(crate) fn de_duration<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
    d.deserialize_any(UnitString {
        parse: duration,
        what: "a duration",
        like: "\"30s\" or \"10m\" (ms, s, m or h)",
    })
}

/// The word that turns a timeout off.
const OFF: &str = "off";

/// `text` as a [`duration`], or None for `"off"`.
fn duration_or_off(text: &str) -> Result<Option<Duration>, String> {
    if text.trim() == OFF {
        return Ok(None);
    }
    duration(text)
        .map(Some)
        .map_err(|why| format!("{why}, or \"off\""))
}

/// [`de_duration`] for a key `"off"` turns off (None).
pub(crate) fn de_duration_or_off<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Duration>, D::Error> {
    d.deserialize_any(UnitString {
        parse: duration_or_off,
        what: "a duration",
        like: "\"5m\" or \"off\"",
    })
}

/// `d` as its unit string, or `"off"` for None.
pub(crate) fn duration_or_off_text(d: Option<Duration>) -> String {
    d.map_or_else(|| OFF.to_string(), duration_text)
}

/// [`memory`] for serde: `"64MiB"`; a bare number is refused.
pub(crate) fn de_memory<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    d.deserialize_any(UnitString {
        parse: memory,
        what: "a size",
        like: "\"64MiB\" or \"1GiB\"",
    })
}

#[cfg(test)]
mod tests;
