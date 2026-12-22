//! A tree written as YAML that reads back as the same tree: how a rule made
//! from JSON becomes a file, and the one form two rules are compared in.

use std::fmt::Write as _;

use super::{Entry, Node, Value};

/// The longest name of a map's entry. YAML takes 1024 characters, and an
/// escaped one is up to 10 times as long as its text.
const MAX_KEY: usize = 100;

impl Node {
    /// This tree as YAML.
    pub(crate) fn write(&self) -> String {
        let mut out = String::new();
        value(&mut out, &self.value, 0, false);
        out.trim_start_matches([' ', '\n']).to_string()
    }

    /// `json` as a tree. A `null` in a map is an entry left out, except in
    /// the data under a step's `with` and for `wait-all`, which takes
    /// nothing. None when an entry's name is too long to write.
    pub(crate) fn from_json(json: &serde_json::Value) -> Option<Self> {
        node(json, false)
    }
}

fn node(json: &serde_json::Value, data: bool) -> Option<Node> {
    use serde_json::Value as Json;
    let value = match json {
        Json::Null | Json::Bool(_) | Json::Number(_) => Value::Text(json.to_string()),
        Json::String(text) => Value::Quoted(text.clone()),
        Json::Array(items) => {
            Value::List((items.iter().map(|i| node(i, data))).collect::<Option<_>>()?)
        }
        Json::Object(map) => Value::Map(
            (map.iter())
                .filter(|(name, value)| data || !value.is_null() || *name == "wait-all")
                .map(|(name, value)| entry(name, value, data))
                .collect::<Option<_>>()?,
        ),
    };
    Some(Node { line: 0, value })
}

fn entry(name: &str, value: &serde_json::Value, data: bool) -> Option<Entry> {
    if name.chars().count() > MAX_KEY {
        return None;
    }
    Some(Entry {
        key: name.to_string(),
        line: 0,
        value: node(value, data || name == "with")?,
    })
}

/// What an unquoted value is in a step's data: a number, `true`, `false` or
/// `null` when it is written exactly as JSON writes it, else its text. So
/// `1.10` and `015` stay the text they are.
pub(crate) fn plain_json(text: &str) -> serde_json::Value {
    let scalar = |json: &serde_json::Value| {
        let written = json.to_string();
        !(json.is_string() || json.is_array() || json.is_object()) && written == text
    };
    (serde_json::from_str(text).ok())
        .filter(scalar)
        .unwrap_or_else(|| text.into())
}

/// `given` after a `name:`, or after a `-` (`listed`), its own lines `depth`
/// levels in.
fn value(out: &mut String, given: &Value, depth: usize, listed: bool) {
    match given {
        Value::Empty => {}
        Value::Text(text) | Value::Cut(text) => {
            out.push(' ');
            if plain_json(text).is_string() {
                string(out, text, depth);
            } else {
                out.push_str(text);
            }
        }
        Value::Quoted(text) => {
            out.push(' ');
            string(out, text, depth);
        }
        Value::List(items) if items.is_empty() => out.push_str(" []"),
        Value::Map(entries) if entries.is_empty() => out.push_str(" {}"),
        Value::List(items) => {
            for (n, item) in items.iter().enumerate() {
                line(out, depth, listed && n == 0);
                out.push('-');
                value(out, &item.value, depth + 1, true);
            }
        }
        Value::Map(entries) => {
            for (n, entry) in entries.iter().enumerate() {
                line(out, depth, listed && n == 0);
                string(out, &entry.key, 0);
                out.push(':');
                value(out, &entry.value.value, depth + 1, false);
            }
        }
    }
    if depth == 0 {
        out.push('\n');
    }
}

/// A new line, or the rest of the one with the `-` on it.
fn line(out: &mut String, depth: usize, on_the_dash: bool) {
    if on_the_dash {
        out.push(' ');
    } else {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    }
}

/// `text` as text: bare when it is a word, a `|` block when it has lines a
/// block keeps, else in quotes. A map entry's name (`depth` 0) is no block.
fn string(out: &mut String, text: &str, depth: usize) {
    let word = text.starts_with(|c: char| c.is_ascii_alphabetic())
        && (text.chars()).all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'));
    if word && plain_json(text).is_string() {
        out.push_str(text);
    } else if depth > 0 && fits_block(text) {
        out.push_str(if text.ends_with('\n') { "|" } else { "|-" });
        for part in text.lines() {
            out.push('\n');
            if !part.is_empty() {
                out.extend(std::iter::repeat_n("  ", depth));
                out.push_str(part);
            }
        }
    } else {
        quoted(out, text);
    }
}

/// Whether a `|` block gives `text` back exactly.
fn fits_block(text: &str) -> bool {
    text.trim_end_matches('\n').contains('\n')
        && !text.ends_with("\n\n")
        && !text.starts_with([' ', '\n'])
        && text.chars().all(|c| c == '\n' || !needs_escape(c))
        && (text.lines()).all(|l| l.is_empty() || !l.trim().is_empty())
}

fn quoted(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if needs_escape(c) => {
                write!(out, "\\U{:08X}", u32::from(c)).expect("a String takes every write");
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Control characters, and those YAML takes for a line break or a file mark.
fn needs_escape(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
        )
}
