//! Grep's result as data ([`GrepTool`](super::GrepTool)'s
//! [`output_schema`](haest_core::Tool::output_schema)), read back from the
//! same rg lines the model's text is made of, so the two never disagree.
//!
//! rg prints a match line as `path:line:text` and a context line as
//! `path-line-text`, with `--` between context groups; given one file as the
//! target it leaves the path out. A path is told from the text by the target
//! rg was given (every printed path starts with it), and inside a context
//! group by the one path all its lines share. The data's paths are then
//! made absolute, the form Glob's are in, so a program can join the two.

use std::path::Path;

use haest_core::fs::resolve_path;
use serde_json::{Value, json};

/// An `output_mode`: what rg prints, and the shape of the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Files,
    Content,
    Count,
}

impl Mode {
    /// The mode `word` names; None for a word that is no mode.
    pub(super) fn of(word: &str) -> Option<Self> {
        match word {
            "files_with_matches" => Some(Self::Files),
            "content" => Some(Self::Content),
            "count" => Some(Self::Count),
            _ => None,
        }
    }

    /// rg's flag for it.
    pub(super) fn flag(self) -> &'static str {
        match self {
            Self::Files => "-l",
            Self::Content => "-n",
            Self::Count => "-c",
        }
    }

    /// The data for a search with no match.
    pub(super) fn empty(self) -> Value {
        self.data(Vec::new(), false)
    }

    fn data(self, items: Vec<Value>, truncated: bool) -> Value {
        let key = match self {
            Self::Files => "files",
            Self::Content => "matches",
            Self::Count => "counts",
        };
        json!({ key: items, "truncated": truncated })
    }
}

/// The schema of the data, one shape per mode.
pub(super) fn schema() -> Value {
    let cut = json!({"type": "boolean", "description": "Some output is missing: a cap left it out, or rg could not read some files"});
    json!({"anyOf": [
        {
            "type": "object",
            "description": "output_mode files_with_matches",
            "properties": {"files": {"type": "array", "items": {"type": "string"}}, "truncated": cut},
            "required": ["files", "truncated"]
        },
        {
            "type": "object",
            "description": "output_mode content: the matching lines (no context lines)",
            "properties": {
                "matches": {"type": "array", "items": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                        "line": {"type": "number", "description": "1-based"},
                        "text": {"type": "string"}
                    },
                    "required": ["path", "line", "text"]
                }},
                "truncated": cut
            },
            "required": ["matches", "truncated"]
        },
        {
            "type": "object",
            "description": "output_mode count: matching lines per file",
            "properties": {
                "counts": {"type": "array", "items": {
                    "type": "object",
                    "properties": {"path": {"type": "string"}, "count": {"type": "number"}},
                    "required": ["path", "count"]
                }},
                "truncated": cut
            },
            "required": ["counts", "truncated"]
        }
    ]})
}

/// How rg was asked: `target` as rg was given it, the directory it ran in,
/// and whether context lines were asked for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Search<'a> {
    pub mode: Mode,
    pub target: &'a str,
    pub cwd: &'a Path,
    pub context: bool,
}

impl Search<'_> {
    /// `item` with its path absolute, as Glob's are: rg prints them as it
    /// was given the target, relative to where it ran.
    fn absolute(&self, mut item: Value) -> Value {
        let resolve = |p: &str| Value::String(resolve_path(self.cwd, p).display().to_string());
        match &mut item {
            Value::String(path) => resolve(path),
            Value::Object(fields) => {
                if let Some(Value::String(path)) = fields.get("path") {
                    let path = resolve(path);
                    fields.insert("path".into(), path);
                }
                item
            }
            _ => item,
        }
    }
}

/// The data for `lines`, the rg lines kept (head_limit applied). `cut`:
/// some of the output is already missing (a clipped line, files rg could
/// not read). Kept to `size`, the text's own: past
/// it, the rest is left out and `truncated` says so. Every path is
/// absolute.
pub(super) fn data(search: Search<'_>, lines: &[String], cut: bool, size: usize) -> Value {
    let mut budget = size;
    let mut truncated = cut;
    let mut kept = Vec::new();
    for item in items(search, lines).into_iter().map(|i| search.absolute(i)) {
        let size = item.to_string().len();
        if size > budget {
            truncated = true;
            break;
        }
        budget -= size;
        kept.push(item);
    }
    search.mode.data(kept, truncated)
}

fn items(search: Search<'_>, lines: &[String]) -> Vec<Value> {
    let Search {
        mode,
        target,
        context,
        ..
    } = search;
    // A printed path starts with the target; a single file's lines carry none.
    let prefix = format!("{}/", target.trim_end_matches('/'));
    let named = lines.iter().any(|l| l.starts_with(&prefix));
    match mode {
        Mode::Files => lines.iter().map(|l| json!(l)).collect(),
        Mode::Count => lines
            .iter()
            .filter_map(|l| {
                let (path, n) = match l.rsplit_once(':') {
                    Some((path, n)) if named => (path, n),
                    _ => (target, l.as_str()),
                };
                Some(json!({"path": path, "count": n.parse::<u64>().ok()?}))
            })
            .collect(),
        Mode::Content if !named => lines.iter().filter_map(|l| hit(target, l)).collect(),
        Mode::Content if !context => lines.iter().filter_map(|l| own_hit(l)).collect(),
        Mode::Content => lines
            .split(|l| l == "--")
            .flat_map(|group| match shared_path(group) {
                Some(path) => group
                    .iter()
                    .filter_map(|l| hit(path, l.strip_prefix(path)?.strip_prefix(':')?))
                    .collect::<Vec<_>>(),
                None => group.iter().filter_map(|l| own_hit(l)).collect(),
            })
            .collect(),
    }
}

/// `N:text` in `path`; None for a context line (`N-text`) or anything else.
fn hit(path: &str, rest: &str) -> Option<Value> {
    let (n, text) = rest.split_once(':')?;
    let line = n.parse::<u64>().ok()?;
    Some(json!({"path": path, "line": line, "text": text}))
}

/// `path:N:text`, the path being what comes before the first `:N:`.
fn own_hit(line: &str) -> Option<Value> {
    let path = match_path(line)?;
    hit(path, &line[path.len() + 1..])
}

/// The path every line of a context group starts with (rg prints one
/// file's lines per group): of the candidates, what comes before each
/// line's first `:N:`, the shortest that every line carries.
fn shared_path(group: &[String]) -> Option<&str> {
    let starts = |line: &str, path: &str| {
        line.strip_prefix(path).is_some_and(|rest| {
            let mut chars = rest.chars();
            let sep = chars.next();
            let digits: String = chars.clone().take_while(char::is_ascii_digit).collect();
            matches!(sep, Some(':' | '-'))
                && !digits.is_empty()
                && rest[1 + digits.len()..].starts_with(sep.unwrap_or(':'))
        })
    };
    let mut candidates: Vec<&str> = group.iter().filter_map(|l| match_path(l)).collect();
    candidates.sort_by_key(|c| c.len());
    candidates.dedup();
    candidates
        .into_iter()
        .find(|p| group.iter().all(|l| starts(l, p)))
}

/// What comes before the first `:N:` of `line`.
fn match_path(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while let Some(at) = line[i..].find(':').map(|a| a + i) {
        let digits = bytes[at + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits > 0 && bytes.get(at + 1 + digits) == Some(&b':') {
            return Some(&line[..at]);
        }
        i = at + 1;
    }
    None
}

#[cfg(test)]
mod tests;
