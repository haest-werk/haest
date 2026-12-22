//! YAML that cannot be silently misread. A YAML loader guesses types
//! (`1.10` is 1.1), drops text it takes for a comment (`Fix issue #12`) and
//! loads `if: !ok` as nothing. So this reads the parser's EVENTS, each
//! value's raw text and place, and refuses what could mean something other
//! than it says. What a value is, the rule's schema decides.

use yaml_rust2::{
    Event,
    parser::Parser,
    scanner::{Marker, TScalarStyle},
};

/// The deepest a file may nest: a rule needs about 8 levels.
const MAX_DEPTH: usize = 32;

/// The longest a file may be, in bytes.
const MAX_BYTES: usize = 256 * 1024;

/// Why a text is no YAML this crate reads. Lines count from 1.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum YamlError {
    /// The YAML parser refused it.
    #[error("line {line}: {what} (a value with special characters in it needs quotes around it)")]
    Syntax {
        /// Where.
        line: usize,
        /// The parser's words.
        what: String,
    },
    /// An unquoted value starts with a character YAML gives a meaning of its
    /// own (`*`, `&` or `!`), so its text would be lost.
    #[error("line {line}: put quotes around a value that starts with `{first}`")]
    NeedsQuotes {
        /// Where.
        line: usize,
        /// The character it starts with.
        first: char,
    },
    /// A line starting with `#` under a `|` block, indented less than the
    /// block: YAML drops it as a comment.
    #[error("line {line}: indent this block evenly: a line in it that starts with # would be lost")]
    LostLine {
        /// Where the block starts.
        line: usize,
    },
    /// The same key twice in one map.
    #[error("line {line}: `{key}` is given twice")]
    RepeatedKey {
        /// Where the second one is.
        line: usize,
        /// The key.
        key: String,
    },
    /// A key that is not plain text (a list, a map, nothing).
    #[error("line {line}: a key must be text")]
    KeyNotText {
        /// Where.
        line: usize,
    },
    /// More than one document in the file (`---`).
    #[error("line {line}: a file holds one document")]
    SecondDocument {
        /// Where the second one starts.
        line: usize,
    },
    /// Nested deeper than any rule needs.
    #[error("line {line}: nested too deep")]
    TooDeep {
        /// Where.
        line: usize,
    },
    /// Longer than any rule needs.
    #[error("the file is longer than {} KB", MAX_BYTES / 1024)]
    TooLong,
    /// Nothing but blanks and comments.
    #[error("the file is empty")]
    Nothing,
}

/// A value and the line it starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Node {
    pub(crate) line: usize,
    pub(crate) value: Value,
}

/// What a value is, as it was written: no type is guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    /// `key:` with nothing readable after it. Only a key that takes nothing
    /// (`wait-all:`) may have it.
    Empty,
    /// The text, exactly.
    Text(String),
    /// The text up to a ` #`, where YAML takes the rest for a comment. Fine
    /// after an id or a duration; a key that takes free text refuses it.
    Cut(String),
    List(Vec<Node>),
    Map(Vec<Entry>),
}

/// One `key: value` of a map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) key: String,
    pub(crate) line: usize,
    pub(crate) value: Node,
}

/// `text` read as one YAML document.
pub(crate) fn read(text: &str) -> Result<Node, YamlError> {
    if text.len() > MAX_BYTES {
        return Err(YamlError::TooLong);
    }
    let source = Source::new(text);
    let mut parser = Parser::new(text.chars());
    let mut tree = Tree::default();
    // Pulled one at a time: the crate's own `load` recurses once a level.
    loop {
        let (event, mark) = parser.next_token().map_err(|e| YamlError::Syntax {
            line: e.marker().line(),
            what: e.info().to_string(),
        })?;
        if event == Event::StreamEnd {
            return tree.root.ok_or(YamlError::Nothing);
        }
        tree.take(event, mark, &source)?;
    }
}

/// The tree as far as it is read.
#[derive(Default)]
struct Tree {
    root: Option<Node>,
    /// The lists and maps still open, each with the line it starts on and
    /// what it holds so far (a map: key, value, key, value).
    open: Vec<(usize, Vec<Node>)>,
    documents: usize,
}

impl Tree {
    fn take(&mut self, event: Event, mark: Marker, source: &Source<'_>) -> Result<(), YamlError> {
        let line = mark.line();
        match event {
            Event::DocumentStart => {
                self.documents += 1;
                if self.documents > 1 {
                    return Err(YamlError::SecondDocument { line });
                }
            }
            Event::Alias(_) => return Err(YamlError::NeedsQuotes { line, first: '*' }),
            Event::Scalar(text, style, anchor, tag) => {
                marked(source.written_line(mark), anchor, tag.is_some())?;
                let value = scalar(text, style, mark, source)?;
                self.put(Node { line, value });
            }
            Event::SequenceStart(anchor, tag) | Event::MappingStart(anchor, tag) => {
                marked(source.written_line(mark), anchor, tag.is_some())?;
                if self.open.len() >= MAX_DEPTH {
                    return Err(YamlError::TooDeep { line });
                }
                self.open.push((line, Vec::new()));
            }
            Event::SequenceEnd => {
                let (line, items) = self.close();
                self.put(Node {
                    line,
                    value: Value::List(items),
                });
            }
            Event::MappingEnd => {
                let (line, items) = self.close();
                self.put(Node {
                    line,
                    value: Value::Map(entries(items)?),
                });
            }
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
        }
        Ok(())
    }

    fn close(&mut self) -> (usize, Vec<Node>) {
        (self.open.pop()).expect("the parser ends only what it started")
    }

    fn put(&mut self, node: Node) {
        match self.open.last_mut() {
            Some((_, items)) => items.push(node),
            None => self.root = Some(node),
        }
    }
}

/// An anchor or a tag: the start of the text the writer meant.
fn marked(line: usize, anchor: usize, tagged: bool) -> Result<(), YamlError> {
    let first = match (tagged, anchor > 0) {
        (true, _) => '!',
        (false, true) => '&',
        (false, false) => return Ok(()),
    };
    Err(YamlError::NeedsQuotes { line, first })
}

fn scalar(
    text: String,
    style: TScalarStyle,
    mark: Marker,
    source: &Source<'_>,
) -> Result<Value, YamlError> {
    let quoted = matches!(
        style,
        TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted
    );
    if style == TScalarStyle::Plain && source.cut_by_comment(&text, mark) {
        return Ok(Value::Cut(text));
    }
    if style == TScalarStyle::Literal && source.loses_a_line(&text, mark) {
        return Err(YamlError::LostLine {
            line: source.written_line(mark),
        });
    }
    Ok(if !quoted && text.trim().is_empty() {
        Value::Empty
    } else {
        Value::Text(text)
    })
}

/// A map's keys and values, as the parser gives them, paired.
fn entries(items: Vec<Node>) -> Result<Vec<Entry>, YamlError> {
    let mut entries: Vec<Entry> = Vec::with_capacity(items.len() / 2);
    let mut items = items.into_iter();
    while let (Some(key), Some(value)) = (items.next(), items.next()) {
        let line = key.line;
        let Value::Text(key) = key.value else {
            return Err(YamlError::KeyNotText { line });
        };
        if entries.iter().any(|e| e.key == key) {
            return Err(YamlError::RepeatedKey { line, key });
        }
        entries.push(Entry { key, line, value });
    }
    Ok(entries)
}

/// The text itself, to see what the parser left out.
struct Source<'a> {
    chars: Vec<char>,
    lines: Vec<&'a str>,
}

impl<'a> Source<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            chars: text.chars().collect(),
            lines: text.lines().collect(),
        }
    }

    /// Whether the parser ended the unquoted value `text` at a ` #`.
    fn cut_by_comment(&self, text: &str, mark: Marker) -> bool {
        let rest = self.chars.get(mark.index()..).unwrap_or_default();
        // Matched blanks aside: the parser folds a value's line breaks.
        let mut rest = rest.iter().copied().filter(|c| !c.is_whitespace());
        let whole = (text.chars().filter(|c| !c.is_whitespace())).all(|c| rest.next() == Some(c));
        !whole || self.comment_follows(text, mark)
    }

    /// Whether a `#` comes next on the line `text` ends on.
    fn comment_follows(&self, text: &str, mark: Marker) -> bool {
        let mut at = mark.index();
        for want in text.chars().filter(|c| !c.is_whitespace()) {
            while self.chars.get(at).is_some_and(|c| *c != want) {
                at += 1;
            }
            at += 1;
        }
        let rest = self.chars.get(at..).unwrap_or_default();
        rest.iter().find(|c| !matches!(c, ' ' | '\t')) == Some(&'#')
    }

    /// Whether a `#` line right after the `|` block `text` is one its writer
    /// meant as part of it: indented past the block's key.
    fn loses_a_line(&self, text: &str, mark: Marker) -> bool {
        let header = self.written_line(mark) - 1;
        let key = (self.lines.get(header)).map_or(0, |l| {
            l.chars().take_while(|c| matches!(c, ' ' | '-')).count()
        });
        let held = text.lines().filter(|l| !l.trim().is_empty()).count();
        (self.lines.iter().skip(header + 1))
            .filter(|l| !l.trim().is_empty())
            .nth(held)
            .is_some_and(|next| {
                let body = next.trim_start();
                body.starts_with('#') && next.len() - body.len() > key
            })
    }

    /// The line, counted from 1, that holds what `mark` belongs to. The
    /// parser marks a block at its text, and a tag with no value at the next
    /// token: with nothing before the mark on its own line, it is the last
    /// line before with something on it.
    fn written_line(&self, mark: Marker) -> usize {
        let before = &self.chars[..mark.index().min(self.chars.len())];
        let line = before.iter().filter(|c| **c == '\n').count();
        let mut on_it = before.iter().rev().take_while(|c| **c != '\n');
        if on_it.any(|c| !c.is_whitespace()) {
            return line + 1;
        }
        let written = (self.lines.iter().take(line)).rposition(|l| !l.trim().is_empty());
        written.unwrap_or(line) + 1
    }
}

#[cfg(test)]
mod tests;
