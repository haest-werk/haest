//! Reading a tree as a rule: every value through one of these, so a wrong
//! one is noted with its place and the reading goes on to the next.

use std::time::Duration;

use super::{duration, scope::Scope};
use crate::{
    Host,
    condition::Condition,
    problem::{Problem, ProblemKind, nearest},
    rule::TriggerKind,
    yaml::{Entry, Node, Value},
};

/// The most expressions in a rule: each is parsed on a thread of its own.
const MAX_EXPRESSIONS: usize = 500;

pub(super) struct Reader<'h> {
    pub(super) host: &'h Host,
    pub(super) problems: Vec<Problem>,
    /// What the rule names under `on`, with those that are wrong: what is
    /// wrong with one is said there, not at each use of its fields.
    pub(super) triggers: Vec<TriggerKind>,
    /// The fields of the program's own events it names.
    pub(super) own_fields: Vec<String>,
    /// One of them is a poll with `each`.
    pub(super) each: bool,
    /// The names of the `inputs` it takes.
    pub(super) inputs: Vec<String>,
    expressions: usize,
}

/// A value and where it is.
#[derive(Debug, Clone)]
pub(super) struct At<'n> {
    pub(super) node: &'n Node,
    pub(super) place: String,
}

/// A map whose keys are all known.
#[derive(Debug)]
pub(super) struct Fields<'n> {
    pub(super) at: At<'n>,
    entries: &'n [Entry],
}

impl<'n> At<'n> {
    /// The items of a list, or the one value that stands for a list of one.
    pub(super) fn items(&self) -> Vec<At<'n>> {
        match &self.node.value {
            Value::List(items) => (items.iter().enumerate())
                .map(|(n, node)| At {
                    node,
                    place: format!("{}[{n}]", self.place),
                })
                .collect(),
            _ => vec![self.clone()],
        }
    }
}

impl<'n> Fields<'n> {
    pub(super) fn get(&self, key: &str) -> Option<At<'n>> {
        (self.entries.iter().find(|e| e.key == key)).map(|e| self.child(e))
    }

    pub(super) fn all(&self) -> impl Iterator<Item = (&'n str, At<'n>)> {
        (self.entries.iter()).map(|e| (e.key.as_str(), self.child(e)))
    }

    fn child(&self, entry: &'n Entry) -> At<'n> {
        let place = match self.at.place.as_str() {
            "" => entry.key.clone(),
            outer => format!("{outer}.{}", entry.key),
        };
        At {
            node: &entry.value,
            place,
        }
    }
}

impl<'h> Reader<'h> {
    pub(super) fn new(host: &'h Host) -> Self {
        Self {
            host,
            problems: Vec::new(),
            triggers: Vec::new(),
            own_fields: Vec::new(),
            each: false,
            inputs: Vec::new(),
            expressions: 0,
        }
    }

    pub(super) fn wrong(&mut self, at: &At<'_>, kind: ProblemKind) {
        self.wrong_on(at.node.line, at, kind);
    }

    fn wrong_on(&mut self, line: usize, at: &At<'_>, kind: ProblemKind) {
        self.problems.push(Problem {
            line: Some(line),
            place: at.place.clone(),
            kind,
        });
    }

    pub(super) fn expected<T>(&mut self, at: &At<'_>, what: &str) -> Option<T> {
        self.wrong(at, ProblemKind::Expected { what: what.into() });
        None
    }

    /// A map with any keys.
    pub(super) fn open_map<'n>(&mut self, at: &At<'n>) -> Option<Fields<'n>> {
        match &at.node.value {
            Value::Map(entries) => Some(Fields {
                at: at.clone(),
                entries,
            }),
            Value::Empty => Some(Fields {
                at: at.clone(),
                entries: &[],
            }),
            _ => self.expected(at, "a map of keys and values"),
        }
    }

    /// A map with none but `keys`.
    pub(super) fn map<'n>(&mut self, at: &At<'n>, keys: &[&str]) -> Option<Fields<'n>> {
        let fields = self.open_map(at)?;
        self.only(&fields, keys);
        Some(fields)
    }

    pub(super) fn only(&mut self, fields: &Fields<'_>, keys: &[&str]) {
        let given = fields.entries.iter();
        for entry in given.filter(|entry| !keys.contains(&entry.key.as_str())) {
            let key = entry.key.as_str();
            let kind = match key {
                "jobs" | "runs-on" | "strategy" | "matrix" | "needs" => {
                    ProblemKind::NoJobs { key: key.into() }
                }
                _ => ProblemKind::UnknownKey {
                    key: key.into(),
                    nearest: nearest(key, keys.iter().copied()),
                },
            };
            self.wrong_on(entry.line, &fields.child(entry), kind);
        }
    }

    /// `key` of `fields`, which must be there.
    pub(super) fn needed<'n>(&mut self, fields: &Fields<'n>, key: &str) -> Option<At<'n>> {
        let found = fields.get(key);
        if found.is_none() {
            self.wrong(&fields.at, ProblemKind::Missing { key: key.into() });
        }
        found
    }

    /// Free text: a ` #` in it must not have cut it.
    pub(super) fn text<'n>(&mut self, at: &At<'n>) -> Option<&'n str> {
        match &at.node.value {
            // Nothing, to any other reader of YAML.
            Value::Text(text) if matches!(text.as_str(), "null" | "~") => self.expected(at, "text"),
            Value::Text(text) | Value::Quoted(text) if !text.trim().is_empty() => Some(text),
            Value::Cut(_) => {
                self.wrong(at, ProblemKind::CutByComment);
                None
            }
            _ => self.expected(at, "text"),
        }
    }

    /// A value a comment may follow: a name, a number, a duration.
    fn word<'n>(&mut self, at: &At<'n>, what: &str) -> Option<&'n str> {
        match &at.node.value {
            Value::Text(text) | Value::Quoted(text) | Value::Cut(text) => Some(text),
            _ => self.expected(at, what),
        }
    }

    /// A name: letters, digits, `_`, and `-` where `dashes`.
    pub(super) fn name(&mut self, at: &At<'_>, dashes: bool) -> Option<String> {
        let what = if dashes {
            "a name of letters, digits, `-` and `_`, 64 at most"
        } else {
            "a name of letters, digits and `_`, 64 at most, not starting with a digit"
        };
        let name = self.word(at, what)?;
        let good = (1..=64).contains(&name.len())
            && (name.chars()).all(|c| c.is_ascii_alphanumeric() || c == '_' || dashes && c == '-')
            && (dashes || !name.starts_with(|c: char| c.is_ascii_digit()));
        if good {
            Some(name.to_string())
        } else {
            self.expected(at, what)
        }
    }

    pub(super) fn yes(&mut self, at: &At<'_>) -> Option<bool> {
        match self.word(at, "`true` or `false`")? {
            "true" => Some(true),
            "false" => Some(false),
            _ => self.expected(at, "`true` or `false`"),
        }
    }

    pub(super) fn number(&mut self, at: &At<'_>, most: u32) -> Option<u32> {
        let what = format!("a whole number from 1 to {most}");
        match self.word(at, &what)?.parse() {
            Ok(n) if (1..=most).contains(&n) => Some(n),
            _ => self.expected(at, &what),
        }
    }

    /// Dollars.
    pub(super) fn usd(&mut self, at: &At<'_>) -> Option<f64> {
        let what = "an amount of dollars above 0, written here";
        let read = self.word(at, what)?.trim_start_matches('$').parse();
        match read {
            Ok(usd) if f64::is_finite(usd) && usd > 0.0 => Some(usd),
            _ => self.expected(at, what),
        }
    }

    pub(super) fn duration(&mut self, at: &At<'_>) -> Option<Duration> {
        let what = "a length of time, as `30s`, `5m` or `1h30m`";
        let text = self.word(at, what)?;
        duration::duration(text).or_else(|| self.expected(at, what))
    }

    /// One of the words `choices` pairs with a value.
    pub(super) fn one_of<T: Copy>(&mut self, at: &At<'_>, choices: &[(&str, T)]) -> Option<T> {
        let what = || {
            let words: Vec<_> = choices
                .iter()
                .map(|(word, _)| format!("`{word}`"))
                .collect();
            words.join(" or ")
        };
        let given = self.word(at, &what())?;
        (choices.iter().find(|(word, _)| *word == given))
            .map(|(_, value)| *value)
            .or_else(|| self.expected(at, &what()))
    }

    /// One text, or a list of them.
    pub(super) fn texts(&mut self, at: &At<'_>) -> Vec<String> {
        (at.items().iter())
            .filter_map(|item| self.text(item).map(str::to_string))
            .collect()
    }

    /// An expression, with or without the `${{ }}` around it.
    pub(super) fn condition(&mut self, at: &At<'_>, scope: &Scope<'_>) -> Option<Condition> {
        let text = self.text(at)?;
        let inner = match text.trim().strip_prefix("${{") {
            Some(rest) => rest.strip_suffix("}}").unwrap_or(rest),
            None => text,
        };
        self.expression(at, inner, scope)
    }

    pub(super) fn expression(
        &mut self,
        at: &At<'_>,
        text: &str,
        scope: &Scope<'_>,
    ) -> Option<Condition> {
        self.expressions += 1;
        if self.expressions > MAX_EXPRESSIONS {
            // Said once: there may be thousands.
            if self.expressions == MAX_EXPRESSIONS + 1 {
                let what = format!("one of {MAX_EXPRESSIONS} expressions at most");
                self.expected::<()>(at, &what);
            }
            return None;
        }
        let before = self.problems.len();
        let found = Condition::compile(text.trim(), &scope.names())
            .map_err(|e| self.wrong(at, ProblemKind::Condition(e)))
            .ok()?;
        for path in found.paths() {
            if let Err(kind) = scope.check(&path) {
                self.wrong(at, kind);
            }
        }
        (self.problems.len() == before).then_some(found)
    }
}
