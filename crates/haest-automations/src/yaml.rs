//! YAML that cannot be silently misread. A YAML loader guesses types
//! (`1.10` is 1.1), drops text it takes for a comment (`Fix issue #12`) and
//! loads `if: !ok` as nothing. So this reads the parser's EVENTS, each
//! value's raw text and place, and refuses what could mean something other
//! than it says. What a value is, the rule's schema decides.

mod source;
mod write;

use std::collections::HashSet;

use yaml_rust2::{
    Event,
    parser::Parser,
    scanner::{Marker, TScalarStyle},
};

/// The deepest a file may nest: a rule needs about 8 levels.
const MAX_DEPTH: usize = 32;

/// The longest a file may be, in bytes.
pub(crate) const MAX_BYTES: usize = 256 * 1024;

/// The longest name of a map's entry. YAML takes 1024 characters, and an
/// escaped one is up to 10 times as long as its text.
const MAX_KEY: usize = 100;

use source::Source;
pub(crate) use write::plain_json;

/// Why a text is no YAML this crate reads. Lines count from 1.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum YamlError {
    /// The YAML parser refused it.
    #[error("line {line}: {what} (a value with special characters in it needs quotes around it)")]
    #[non_exhaustive]
    Syntax {
        /// Where.
        line: usize,
        /// The parser's words.
        what: String,
    },
    /// An unquoted value starts with a character YAML gives a meaning of its
    /// own (`*`, `&` or `!`), so its text would be lost.
    #[error("line {line}: put quotes around a value that starts with `{first}`")]
    #[non_exhaustive]
    NeedsQuotes {
        /// Where.
        line: usize,
        /// The character it starts with.
        first: char,
    },
    /// A line starting with `#` under a `|` block, indented less than the
    /// block: YAML drops it as a comment.
    #[error("line {line}: indent this block evenly: a line in it that starts with # would be lost")]
    #[non_exhaustive]
    LostLine {
        /// Where the block starts.
        line: usize,
    },
    /// The same key twice in one map.
    #[error("line {line}: `{key}` is given twice")]
    #[non_exhaustive]
    RepeatedKey {
        /// Where the second one is.
        line: usize,
        /// The key.
        key: String,
    },
    /// A key that is not plain text (a list, a map, nothing).
    #[error("line {line}: a key must be text")]
    #[non_exhaustive]
    KeyNotText {
        /// Where.
        line: usize,
    },
    /// More than one document in the file (`---`).
    #[error("line {line}: a file holds one document")]
    #[non_exhaustive]
    SecondDocument {
        /// Where the second one starts.
        line: usize,
    },
    /// A key longer than any rule needs.
    #[error("line {line}: a key has {MAX_KEY} characters at most")]
    #[non_exhaustive]
    LongKey {
        /// Where.
        line: usize,
    },
    /// Nested deeper than any rule needs.
    #[error("line {line}: nested too deep")]
    #[non_exhaustive]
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
    /// An unquoted value's text, exactly: a number, a word, a sentence.
    Text(String),
    /// Text in quotes or in a `|` or `>` block: text whatever it looks like.
    Quoted(String),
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
    if style == TScalarStyle::Plain && source.cut_by_comment(&text, mark) {
        return Ok(Value::Cut(text));
    }
    if style == TScalarStyle::Literal && source.loses_a_line(&text, mark) {
        return Err(YamlError::LostLine {
            line: source.written_line(mark),
        });
    }
    Ok(match style {
        TScalarStyle::SingleQuoted | TScalarStyle::DoubleQuoted => Value::Quoted(text),
        _ if text.trim().is_empty() => Value::Empty,
        TScalarStyle::Plain => Value::Text(text),
        TScalarStyle::Literal | TScalarStyle::Folded => Value::Quoted(text),
    })
}

/// A map's keys and values, as the parser gives them, paired.
fn entries(items: Vec<Node>) -> Result<Vec<Entry>, YamlError> {
    let mut entries: Vec<Entry> = Vec::with_capacity(items.len() / 2);
    let mut given = HashSet::with_capacity(items.len() / 2);
    let mut items = items.into_iter();
    while let (Some(key), Some(mut value)) = (items.next(), items.next()) {
        let line = key.line;
        let (Value::Text(key) | Value::Quoted(key)) = key.value else {
            return Err(YamlError::KeyNotText { line });
        };
        if key.chars().count() > MAX_KEY {
            return Err(YamlError::LongKey { line });
        }
        if !given.insert(key.clone()) {
            return Err(YamlError::RepeatedKey { line, key });
        }
        // The parser has nothing where it stops at what comes next.
        if value.value == Value::Empty {
            value.line = line;
        }
        entries.push(Entry { key, line, value });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests;
