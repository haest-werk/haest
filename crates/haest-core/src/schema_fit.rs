//! The one check of a JSON value against a JSON Schema, read two ways.
//!
//! - [`fit_input`]: a program's input to a tool (haest-code's Code), as far
//!   as the schema's top level says, and leniently: what the tools read
//!   anyway passes (a number or a flag written as text, `null` for a field
//!   left out). What it refuses never runs.
//! - [`fit_value`]: a value that must be what the schema says (haest-tools'
//!   Agent with `schema`: a subagent's answer), at every level, strictly.
//!
//! Neither is a whole JSON Schema validator. Each says what it judges; what
//! it does not judge passes.

use serde_json::Value;

use crate::tool::JsonMap;

/// How many local `$ref`s in a row are followed at one place in a value;
/// each field and item has its own.
const REF_HOPS: usize = 8;
/// How many schemas [`takes_null`] looks at for one field: alternatives
/// that refer to each other multiply at every hop.
const NULL_VISITS: usize = 64;
/// How many schemas [`fit_value`] checks for one value; past them, the rest
/// passes unjudged. An item of three fields takes four; a schema's `enum`,
/// `required` and `type` lists count one more for every [`NAMES_PER_VISIT`]
/// names, since each is read whole.
pub const VALUE_VISITS: usize = 65_536;
/// How many names of a schema's lists count as one more schema checked.
const NAMES_PER_VISIT: usize = 64;
/// How many schemas [`fit_value`] checks inside each other; deeper, a value
/// passes unjudged. A level of a recursive tree takes about three, so an
/// honest answer stays well within it; the cap keeps the check's stack
/// within a runtime's worker thread (2 MiB) whatever the schema refers to.
pub const VALUE_DEPTH: usize = 256;
/// The most of a value a message quotes.
const QUOTED_CHARS: usize = 60;
/// How many of an `enum`'s members a message names.
const WORDS_SHOWN: usize = 8;

/// Whether `input` fits the tool input schema `schema`, as far as its top
/// level says: every required field there (as `null` only where its schema
/// takes null), no field it does not name (unless it takes any, or an
/// `allOf` / `anyOf` / `oneOf` / `$ref` beside them may name more), each
/// value one of its `enum` (a number by its value) and of its `type` (a
/// number or a flag as text passes; `null` is left out).
///
/// # Errors
///
/// What is wrong, for the caller to put the tool's name and signature to:
/// "missing `a`", "no field `x`", "`k` is 3, not string".
pub fn fit_input(schema: &Value, input: &JsonMap) -> Result<(), String> {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    // Null is a value where the field's schema takes it; anywhere else it
    // is a field left out.
    let nullable = |name: &str| (props.get(name)).is_none_or(|p| takes_null(schema, p));
    let missing: Vec<&str> = required
        .iter()
        .filter_map(Value::as_str)
        .filter(|r| match input.get(*r) {
            None => true,
            Some(Value::Null) => !nullable(r),
            Some(_) => false,
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!("missing {}", listed(&missing)));
    }
    // A combinator or a reference beside the properties may name fields of
    // its own: which, only the tool can say.
    let open = matches!(
        schema.get("additionalProperties"),
        Some(Value::Bool(true) | Value::Object(_))
    ) || ["allOf", "anyOf", "oneOf", "$ref"]
        .iter()
        .any(|k| schema.get(*k).is_some());
    let unknown: Vec<&str> = input
        .keys()
        .map(String::as_str)
        .filter(|k| !props.contains_key(*k))
        .collect();
    if !open && !props.is_empty() && !unknown.is_empty() {
        return Err(format!("no field {}", listed(&unknown)));
    }
    for (key, value) in input {
        let Some(prop) = props.get(key).filter(|_| !value.is_null()) else {
            continue;
        };
        if let Some(allowed) = prop.get("enum").and_then(Value::as_array)
            && !allowed.iter().any(|a| same(a, value, Reading::Lenient))
        {
            return Err(format!("`{key}` is {value}, not one of {}", words(allowed)));
        }
        if let Some(want) = wrong_type(prop, value, Reading::Lenient) {
            return Err(format!("`{key}` is {value}, not {want}"));
        }
    }
    Ok(())
}

/// Whether `value` is what `schema` says, at every level: its `type`
/// (strictly: a number as text is text, an integer has no fraction, `null`
/// only where the schema takes it), `enum` and `const` (a number by its
/// value), an object's `required` fields, its `properties`, and
/// `additionalProperties` (`false`: no field the schema does not name; a
/// schema: every other field fits it), an array's `items` (one schema for
/// every item, or one per place), a local `$ref`, an `anyOf` / `oneOf` (one
/// alternative fits; `oneOf` is not held to exactly one) and an `allOf`
/// (every part fits).
///
/// Not judged, so passing: string formats and patterns, lengths and
/// counts, ranges, `not`, `if`/`then`, `patternProperties` (and so
/// `additionalProperties` beside it: a field `properties` does not name
/// may be one a pattern names), a `$ref` that is not local, a schema past
/// the first [`VALUE_VISITS`] (65,536) a value takes to check, and one
/// nested deeper than [`VALUE_DEPTH`] (256) schemas checked inside each
/// other.
///
/// # Errors
///
/// The first thing that is wrong, by where it is in the value:
/// "missing `findings[0].file`", "`count` is \"3\", not integer",
/// "the value is [], not object".
pub fn fit_value(schema: &Value, value: &Value) -> Result<(), String> {
    let mut check = Check {
        root: schema,
        visits: VALUE_VISITS,
        depth: VALUE_DEPTH,
        quiet: false,
    };
    check.value(schema, value, "", REF_HOPS)
}

/// One [`fit_value`]: the whole schema (where a local `$ref` points), how
/// many schemas it may still check, how many deeper, and whether what is
/// wrong goes unsaid (an `anyOf` alternative's: only whether it fits counts).
struct Check<'a> {
    root: &'a Value,
    visits: usize,
    depth: usize,
    quiet: bool,
}

impl Check<'_> {
    /// Err with `why`, unless nobody reads it.
    fn fail(&self, why: impl FnOnce() -> String) -> Result<(), String> {
        Err(if self.quiet { String::new() } else { why() })
    }

    /// Whether `value`, at `at` in the whole value ("" for the whole), fits
    /// `schema`, `hops` references still to follow. Past the visits or the
    /// depth, it passes unjudged.
    fn value(
        &mut self,
        schema: &Value,
        value: &Value,
        at: &str,
        hops: usize,
    ) -> Result<(), String> {
        let Value::Object(m) = schema else {
            // `true`, or no schema at all: anything goes.
            return Ok(());
        };
        if self.visits == 0 || self.depth == 0 {
            return Ok(());
        }
        let names: usize = (["enum", "required", "type"].iter())
            .filter_map(|k| Some(m.get(*k)?.as_array()?.len()))
            .sum();
        self.visits = self.visits.saturating_sub(1 + names / NAMES_PER_VISIT);
        self.depth -= 1;
        let judged = self.schema(m, schema, value, at, hops);
        self.depth += 1;
        judged
    }

    /// [`value`](Self::value) of one schema object `m` (`schema` whole).
    fn schema(
        &mut self,
        m: &serde_json::Map<String, Value>,
        schema: &Value,
        value: &Value,
        at: &str,
        hops: usize,
    ) -> Result<(), String> {
        let nullable = m.get("nullable") == Some(&Value::Bool(true));
        if value.is_null() && nullable {
            return Ok(());
        }
        if let Some(r) = m.get("$ref").and_then(Value::as_str) {
            let target = r.strip_prefix('#').and_then(|p| self.root.pointer(p));
            if let (Some(target), true) = (target, hops > 0) {
                self.value(target, value, at, hops - 1)?;
            }
        }
        if let Some(c) = m.get("const")
            && !same(c, value, Reading::Strict)
        {
            return self.fail(|| format!("{} is {}, not {}", named(at), quoted(value), quoted(c)));
        }
        if let Some(allowed) = m.get("enum").and_then(Value::as_array)
            && !allowed.iter().any(|a| same(a, value, Reading::Strict))
        {
            return self.fail(|| {
                let (at, value) = (named(at), quoted(value));
                format!("{at} is {value}, not one of {}", words(allowed))
            });
        }
        if let Some(want) = wrong_type(schema, value, Reading::Strict) {
            return self.fail(|| format!("{} is {}, not {want}", named(at), quoted(value)));
        }
        for key in ["anyOf", "oneOf"] {
            let Some(Value::Array(alts)) = m.get(key) else {
                continue;
            };
            let quiet = std::mem::replace(&mut self.quiet, true);
            let fits = alts.iter().any(|a| self.value(a, value, at, hops).is_ok());
            self.quiet = quiet;
            if !fits {
                return self.fail(|| {
                    let (at, value) = (named(at), quoted(value));
                    format!("{at} is {value}, which fits none of its alternatives")
                });
            }
        }
        if let Some(Value::Array(parts)) = m.get("allOf") {
            for part in parts {
                self.value(part, value, at, hops)?;
            }
        }
        match value {
            Value::Object(fields) => self.object(m, fields, at),
            Value::Array(items) => self.array(m, items, at),
            _ => Ok(()),
        }
    }

    /// An object's fields: the required ones there, each named one fitting
    /// its schema, each other one fitting `additionalProperties` unless
    /// `patternProperties` may name it. Each field follows references of
    /// its own.
    fn object(
        &mut self,
        m: &serde_json::Map<String, Value>,
        fields: &JsonMap,
        at: &str,
    ) -> Result<(), String> {
        let required = m.get("required").and_then(Value::as_array);
        let missing = || {
            (required.into_iter().flatten())
                .filter_map(Value::as_str)
                .filter(|r| !fields.contains_key(*r))
        };
        if missing().next().is_some() {
            return self.fail(|| {
                let names: Vec<String> = missing().map(|r| field(at, r)).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                format!("missing {}", listed(&names))
            });
        }
        let props = m.get("properties").and_then(Value::as_object);
        let patterned = m.contains_key("patternProperties");
        for (key, v) in fields {
            let here = field(at, key);
            match (
                props.and_then(|p| p.get(key)),
                m.get("additionalProperties"),
            ) {
                (Some(prop), _) => self.value(prop, v, &here, REF_HOPS)?,
                (None, _) if patterned => {}
                (None, Some(Value::Bool(false))) => {
                    return self.fail(|| format!("no field `{here}`"));
                }
                (None, Some(other @ Value::Object(_))) => self.value(other, v, &here, REF_HOPS)?,
                (None, _) => {}
            }
        }
        Ok(())
    }

    /// An array's items: each fitting `items`, or the schema for its place.
    /// Each item follows references of its own.
    fn array(
        &mut self,
        m: &serde_json::Map<String, Value>,
        items: &[Value],
        at: &str,
    ) -> Result<(), String> {
        for (i, item) in items.iter().enumerate() {
            let schema = match m.get("items") {
                Some(Value::Array(places)) => places.get(i),
                Some(every) => Some(every),
                None => None,
            };
            if let Some(schema) = schema {
                self.value(schema, item, &format!("{at}[{i}]"), REF_HOPS)?;
            }
        }
        Ok(())
    }
}

/// The field `key` of the object at `at`.
fn field(at: &str, key: &str) -> String {
    if at.is_empty() {
        key.to_string()
    } else {
        format!("{at}.{key}")
    }
}

/// How a message names the place `at`: `` `a.b` ``, or "the value".
fn named(at: &str) -> String {
    if at.is_empty() {
        "the value".into()
    } else {
        format!("`{at}`")
    }
}

/// `value` as JSON, cut to [`QUOTED_CHARS`]. Only its head is ever
/// written: a check that fails often on a big value stays cheap.
fn quoted(value: &Value) -> String {
    let mut head = Head(Vec::new());
    // Err only when the head is full: the rest is not wanted.
    let _ = serde_json::to_writer(&mut head, value);
    let text = String::from_utf8_lossy(&head.0);
    if text.chars().count() <= QUOTED_CHARS {
        return text.into_owned();
    }
    let head: String = text.chars().take(QUOTED_CHARS).collect();
    format!("{head}…")
}

/// The first bytes written to it, enough for one more character than
/// [`QUOTED_CHARS`]; past them, a write fails.
struct Head(Vec<u8>);

impl std::io::Write for Head {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = (QUOTED_CHARS + 1) * 4 - self.0.len();
        if room == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        let n = buf.len().min(room);
        self.0.extend_from_slice(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How a scalar is read against a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// A program's input: a number or a flag written as text passes, an
    /// empty one too, and `null` is a field left out. The tools read all of
    /// those.
    Lenient,
    /// A value that must be what the schema says.
    Strict,
}

/// The type `value` should have been, when `prop` names one it is not.
fn wrong_type(prop: &Value, value: &Value, reading: Reading) -> Option<String> {
    let types: Vec<&str> = match prop.get("type")? {
        Value::String(t) => vec![t.as_str()],
        Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let lenient = reading == Reading::Lenient;
    let fits = |t: &str| match (t, value) {
        ("string", Value::String(_))
        | ("number", Value::Number(_))
        | ("boolean", Value::Bool(_))
        | ("array", Value::Array(_))
        | ("object", Value::Object(_))
        | ("null", Value::Null) => true,
        ("integer", Value::Number(n)) => lenient || whole(n),
        (_, Value::Null) => lenient || prop.get("nullable") == Some(&Value::Bool(true)),
        ("number" | "integer", Value::String(s)) if lenient => {
            s.trim().is_empty() || s.trim().parse::<f64>().is_ok()
        }
        ("boolean", Value::String(s)) if lenient => {
            matches!(s.trim().to_lowercase().as_str(), "" | "true" | "false")
        }
        _ => false,
    };
    (!types.is_empty() && !types.iter().any(|t| fits(t))).then(|| types.join(" or "))
}

/// A number with no fraction: what `integer` takes.
fn whole(n: &serde_json::Number) -> bool {
    n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0)
}

/// Whether `value` is the `enum` member (or `const`) `allowed`. A number is
/// compared by its value (a program has one number for `1` and `1.0`), and
/// read leniently, written as text too, as [`wrong_type`] reads it.
fn same(allowed: &Value, value: &Value, reading: Reading) -> bool {
    match (allowed, value) {
        (Value::Number(a), Value::Number(v)) => a.as_f64() == v.as_f64(),
        (Value::Number(a), Value::String(s)) if reading == Reading::Lenient => {
            s.trim().parse::<f64>().ok() == a.as_f64()
        }
        _ => allowed == value,
    }
}

/// `a`, or `a`, `b`.
fn listed(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    quoted.join(", ")
}

/// An `enum`'s first [`WORDS_SHOWN`] members, each [`quoted`], and how
/// many more there are.
fn words(allowed: &[Value]) -> String {
    let words: Vec<String> = allowed.iter().take(WORDS_SHOWN).map(quoted).collect();
    match allowed.len().saturating_sub(WORDS_SHOWN) {
        0 => words.join(", "),
        more => format!("{} and {more} more", words.join(", ")),
    }
}

/// Whether `schema` (in the schema `root`) takes `null`: by its `nullable`
/// (beside a `$ref` too), `type`, `enum` or `const`, through a local
/// `$ref`, an `anyOf` / `oneOf` (one alternative does) or an `allOf` (every
/// part does), or because it names no type at all. A `$ref` that cannot be
/// followed is not judged, nor a schema past [`NULL_VISITS`]: the tool is.
fn takes_null(root: &Value, schema: &Value) -> bool {
    let mut visits = NULL_VISITS;
    null_fits(root, schema, REF_HOPS, &mut visits)
}

/// [`takes_null`] of one schema, `hops` references and `visits` schemas
/// still to spend.
fn null_fits(root: &Value, schema: &Value, hops: usize, visits: &mut usize) -> bool {
    let Value::Object(m) = schema else {
        return true;
    };
    if *visits == 0 {
        return true;
    }
    *visits -= 1;
    // Beside a reference too: it is the reference's schema made nullable.
    if m.get("nullable") == Some(&Value::Bool(true)) {
        return true;
    }
    if let Some(r) = m.get("$ref").and_then(Value::as_str) {
        let target = r.strip_prefix('#').and_then(|p| root.pointer(p));
        return match target {
            Some(target) if hops > 0 => null_fits(root, target, hops - 1, visits),
            _ => true,
        };
    }
    if let Some(c) = m.get("const") {
        return c.is_null();
    }
    if let Some(Value::Array(allowed)) = m.get("enum") {
        return allowed.contains(&Value::Null);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(Value::Array(alts)) = m.get(key) {
            return alts.iter().any(|a| null_fits(root, a, hops, visits));
        }
    }
    match m.get("type") {
        Some(Value::String(t)) => t == "null",
        Some(Value::Array(types)) => types.iter().any(|t| t == "null"),
        // No type of its own: an object's or an array's keywords make it
        // one, and an `allOf` takes what every part of it takes.
        _ => {
            let shaped = ["properties", "items"].iter().any(|k| m.contains_key(*k));
            let parts = m.get("allOf").and_then(Value::as_array);
            !shaped
                && parts.is_none_or(|parts| parts.iter().all(|p| null_fits(root, p, hops, visits)))
        }
    }
}

#[cfg(test)]
mod tests;
mod types;

pub use types::{TYPE_NAMES, UnknownType, unknown_type};
