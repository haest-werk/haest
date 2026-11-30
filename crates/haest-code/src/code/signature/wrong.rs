//! What a program is told when it calls by a wrong name: a name no tool
//! has, a tool called as a global. Each answer carries the signature line
//! that is right. An input that does not fit is [`Shape::fit`]'s.

use super::{Shape, Shapes, ts::is_identifier};

/// The most signature lines an unknown name is answered with.
const SUGGESTIONS: usize = 3;

impl Shapes {
    /// Why `name` cannot be called from this run: a real tool outside what
    /// the host lets Code call is told so; any other name is unknown, with
    /// the nearest callable tools' signatures, or every callable name when
    /// none is near.
    pub(crate) fn refuse(&self, name: &str) -> String {
        if self.others.iter().any(|o| o == name) {
            return format!(
                "\"{name}\" cannot be called from Code. Callable: {}. Call it as a normal tool instead.",
                self.names().join(", ")
            );
        }
        let mut near: Vec<(usize, &Shape)> = self
            .list
            .iter()
            .filter_map(|s| closeness(name, &s.name).map(|c| (c, s)))
            .collect();
        near.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
        if near.is_empty() {
            return format!(
                "Unknown tool {name}. Callable: {}.",
                self.names().join(", ")
            );
        }
        let lines: Vec<String> = near
            .iter()
            .take(SUGGESTIONS)
            .map(|(_, s)| s.line())
            .collect();
        format!("Unknown tool {name}. Did you mean:\n{}", lines.join("\n"))
    }

    /// An uncaught `ReferenceError: X is not defined` for a callable tool's
    /// name, told how to call it: the program (`source`) called `X(...)` as
    /// a global, or wrote a tool whose name is no identifier after a dot
    /// ([`dotted`](Self::dotted)). None for any other error.
    pub(crate) fn not_defined(&self, error: &str, source: &str) -> Option<String> {
        let rest = error.strip_prefix("ReferenceError: ")?;
        let (name, tail) = rest.split_once(" is not defined")?;
        let shape = self.get(name).or_else(|| self.dotted(name, source))?;
        Some(format!(
            "ReferenceError: {name} is not defined -- call it as await {}({{...}}){tail}\n{}",
            shape.called(),
            shape.line()
        ))
    }

    /// The callable tool `source` wrote as `tools.<its name>`, which reads
    /// `part` out of it as a variable: the name is no identifier, so after
    /// the dot it is an expression (`tools.a-b()` is `tools.a - b()`), and
    /// `part` is one of the identifiers in it after the first. Only a tool
    /// the program wrote that way: a variable it never defined is its own
    /// bug, whichever tool's name holds the word. Of two written names one
    /// of which starts the other, the longer is the one written whole.
    fn dotted(&self, part: &str, source: &str) -> Option<&Shape> {
        let named = |s: &&Shape| {
            !is_identifier(&s.name) && s.name.split(|c| !ident(c)).skip(1).any(|id| id == part)
        };
        (self.list.iter().filter(named))
            .filter(|s| written(source, &format!("tools.{}", s.name)))
            .max_by_key(|s| s.name.len())
    }
}

/// A character of an identifier, as far as a tool's name has them.
fn ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// `text` is in `source` with no more of a name after it.
fn written(source: &str, text: &str) -> bool {
    source
        .match_indices(text)
        .any(|(at, _)| !source[at + text.len()..].starts_with(ident))
}

/// How near `asked` is to the tool `name`, lower nearer; None when not near:
/// the same name in another case, one inside the other (an MCP tool asked by
/// its own part), or a few letters off.
fn closeness(asked: &str, name: &str) -> Option<usize> {
    let (a, n) = (asked.to_lowercase(), name.to_lowercase());
    if a == n {
        return Some(0);
    }
    if a.chars().count() >= 3 && (n.contains(&a) || a.contains(&n)) {
        return Some(1);
    }
    let tail = n.rsplit("__").next().unwrap_or(&n);
    let d = distance(&a, &n).min(distance(&a, tail));
    (d <= (a.chars().count() / 4).max(2)).then_some(1 + d)
}

/// Levenshtein distance, in characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let here = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(here + 1);
            prev = here;
        }
    }
    row[b.len()]
}
