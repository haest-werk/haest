//! The composer: the text the human is writing, several lines when they
//! want (Shift+Enter, Alt+Enter or Ctrl+J), with the line prompt's keys
//! and its history file, and slash commands completed with Tab.

mod draw;

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use haest::wire::GivenBack;
use rustyline::history::{FileHistory, History, SearchDirection};
use unicode_segmentation::UnicodeSegmentation;

pub(super) use self::draw::Layout;

pub(super) struct Composer {
    text: String,
    /// The caret: a byte index into `text` where a character as a terminal
    /// draws it (a grapheme cluster) starts. Only right after typing can it
    /// be inside one, where what was typed joins what follows (half a
    /// flag): the next code point typed completes it, as at the line prompt.
    caret: usize,
    history: FileHistory,
    /// The lines `history` took since it was saved: what `save` merges
    /// into the file.
    added: Vec<String>,
    /// The history entry Up and Down are on; None: the text being written.
    browsing: Option<usize>,
    /// The text being written, kept while Up shows older lines.
    draft: String,
    /// The slash commands Tab completes, without their `/`.
    commands: Vec<String>,
    /// Where the texts the conversation gave back unread go, in the order
    /// they were sent.
    given_back: GivenBack,
}

impl Composer {
    /// An empty composer with the lines in `history` (if any) under Up.
    pub(super) fn new(history: Option<&Path>) -> Self {
        let mut lines = FileHistory::new();
        if let Some(file) = history {
            let _ = lines.load(file);
        }
        Self {
            text: String::new(),
            caret: 0,
            history: lines,
            added: Vec::new(),
            browsing: None,
            draft: String::new(),
            commands: Vec::new(),
            given_back: GivenBack::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The slash commands Tab completes from now on.
    pub(super) fn set_commands(&mut self, commands: Vec<String>) {
        self.commands = commands;
    }

    /// The text, taken: the composer is empty again.
    pub(super) fn take(&mut self) -> String {
        self.caret = 0;
        self.browsing = None;
        std::mem::take(&mut self.text)
    }

    /// `line` in the history, for Up, unless its rules skip it (the line
    /// before it again).
    pub(super) fn remember(&mut self, line: &str) {
        if self.history.add(line).unwrap_or(false) {
            self.added.push(line.to_owned());
        }
    }

    /// The lines added since the last save merged into the history `file`
    /// (its dir made if need be), as the line prompt saves them.
    pub(super) fn save(&mut self, file: &Path) {
        let _ = crate::history::save(&mut self.added, file);
    }

    /// `text` the human typed earlier and that never went out (lines typed
    /// while a turn ran): in front of what they write now (not of an older
    /// line Up shows), a blank line between, the caret where they are
    /// typing. Nothing is sent.
    pub(super) fn put_back(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.back_to_the_draft();
        let front = if self.text.is_empty() {
            text.to_owned()
        } else {
            format!("{text}{}", GivenBack::BETWEEN)
        };
        self.insert_at(0, &front);
    }

    /// `text`, sent as the `sent`th turn and given back unread: in front of
    /// what the human writes now, among the texts given back before it in
    /// the order they were sent ([`GivenBack`]), the caret where they are
    /// typing. Nothing is sent.
    pub(super) fn give_back(&mut self, sent: u64, text: &str) {
        self.back_to_the_draft();
        let (at, put) = self.given_back.place(&self.text, sent, text);
        self.insert_at(at, &put);
    }

    /// While Up shows an older line, back to the text being written, so
    /// what comes back goes in front of it: the draft again, the caret at
    /// its end; or, once the human edited the older line, that edit, the
    /// draft after it (a blank line between), the caret where it was.
    fn back_to_the_draft(&mut self) {
        let Some(i) = self.browsing.take() else {
            return;
        };
        let draft = std::mem::take(&mut self.draft);
        let shown = self.history.get(i, SearchDirection::Forward);
        if matches!(shown, Ok(Some(entry)) if entry.entry == self.text) {
            self.text = draft;
            self.caret = self.text.len();
        } else if !draft.is_empty() {
            self.text.push_str(GivenBack::BETWEEN);
            self.text.push_str(&draft);
        }
    }

    /// `put` into the text at byte `at`, the caret moved on with what it
    /// stood after.
    fn insert_at(&mut self, at: usize, put: &str) {
        self.text.insert_str(at, put);
        if self.caret >= at {
            self.caret += put.len();
        }
    }

    /// `text` at the caret, as typed: a paste's line ends are newlines.
    pub(super) fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.caret, &text);
        self.caret += text.len();
    }

    /// An editing key; any other key does nothing.
    pub(super) fn edit(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('j') if ctrl => self.insert("\n"),
            KeyCode::Enter if alt || key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.insert("\n");
            }
            KeyCode::Char('a') if ctrl => self.caret = self.line_start(),
            KeyCode::Char('e') if ctrl => self.caret = self.line_end(),
            KeyCode::Char('b') if ctrl => self.caret = self.before(),
            KeyCode::Char('f') if ctrl => self.caret = self.after(),
            KeyCode::Char('b') if alt => self.caret = self.word_before(),
            KeyCode::Char('f') if alt => self.caret = self.word_after(),
            KeyCode::Char('u') if ctrl => self.cut(self.line_start()..self.caret),
            KeyCode::Char('k') if ctrl => self.cut(self.caret..self.line_end()),
            KeyCode::Char('w') if ctrl => self.cut(self.word_before()..self.caret),
            KeyCode::Char(c) if !ctrl => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => self.cut(self.before()..self.caret),
            KeyCode::Delete => self.cut(self.caret..self.after()),
            KeyCode::Left if ctrl || alt => self.caret = self.word_before(),
            KeyCode::Right if ctrl || alt => self.caret = self.word_after(),
            KeyCode::Left => self.caret = self.before(),
            KeyCode::Right => self.caret = self.after(),
            KeyCode::Home => self.caret = self.line_start(),
            KeyCode::End => self.caret = self.line_end(),
            KeyCode::Up => self.up(),
            KeyCode::Down => self.down(),
            KeyCode::Tab => self.complete(),
            _ => {}
        }
    }

    /// Ctrl+D with text: the character under the caret goes.
    pub(super) fn delete(&mut self) {
        self.cut(self.caret..self.after());
    }

    fn cut(&mut self, range: std::ops::Range<usize>) {
        self.text.replace_range(range.clone(), "");
        // What was either side can now make one character (a line that
        // ended in `e` joined to one starting with an accent).
        self.caret = cluster_end(&self.text, range.start);
    }

    /// Where the character before the caret starts.
    fn before(&self) -> usize {
        self.text[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    /// Where the character after the caret ends.
    fn after(&self) -> usize {
        self.text[self.caret..]
            .graphemes(true)
            .next()
            .map_or(self.caret, |c| self.caret + c.len())
    }

    fn line_start(&self) -> usize {
        self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.caret + first_line(&self.text[self.caret..]).len()
    }

    /// The start of the word before the caret (spaces before it skipped),
    /// past an accent on the space before it.
    fn word_before(&self) -> usize {
        let head = self.text[..self.caret].trim_end();
        let start = head.trim_end_matches(|c: char| !c.is_whitespace()).len();
        cluster_end(&self.text[..self.caret], start)
    }

    /// The end of the word after the caret.
    fn word_after(&self) -> usize {
        let tail = &self.text[self.caret..];
        let start = tail.len() - tail.trim_start().len();
        let word = &tail[start..];
        let end = word.find(char::is_whitespace).unwrap_or(word.len());
        cluster_end(&self.text, self.caret + start + end)
    }

    /// The caret's column on its line, as the pane draws it.
    fn column(&self) -> usize {
        let line = &self.text[self.line_start()..self.caret];
        line.graphemes(true)
            .fold(0, |column, cluster| column + draw::columns(cluster, column))
    }

    /// Up: the line above the caret's, or on the first line the history
    /// entry before.
    fn up(&mut self) {
        let start = self.line_start();
        if start > 0 {
            let above = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
            self.caret = column_in(&self.text, above, self.column());
            return;
        }
        let at = self.browsing.unwrap_or(self.history.len());
        if let Some(i) = at.checked_sub(1) {
            self.show_entry(Some(i));
        }
    }

    /// Down: the line below the caret's, or on the last line the history
    /// entry after (the text being written after the newest).
    fn down(&mut self) {
        if let Some(i) = self.text[self.caret..].find('\n') {
            let below = self.caret + i + 1;
            self.caret = column_in(&self.text, below, self.column());
            return;
        }
        if let Some(i) = self.browsing {
            let next = i + 1;
            self.show_entry((next < self.history.len()).then_some(next));
        }
    }

    /// History entry `i` in the composer, or (None) the text being written.
    fn show_entry(&mut self, i: Option<usize>) {
        if self.browsing.is_none() {
            self.draft = self.text.clone();
        }
        self.text = match i {
            Some(i) => match self.history.get(i, SearchDirection::Forward) {
                Ok(Some(found)) => found.entry.into_owned(),
                _ => return,
            },
            None => std::mem::take(&mut self.draft),
        };
        self.browsing = i;
        self.caret = self.text.len();
    }

    /// The slash commands the text names the start of, while it is one
    /// word starting with `/` and the caret at its end.
    pub(super) fn completions(&self) -> Vec<&str> {
        let Some(word) = self.text.strip_prefix('/') else {
            return Vec::new();
        };
        if self.caret != self.text.len() || word.contains(char::is_whitespace) {
            return Vec::new();
        }
        let found = self.commands.iter().map(String::as_str);
        found
            .filter(|c| c.starts_with(word) && *c != word)
            .collect()
    }

    /// Tab: the one command the text starts, and a space; with several,
    /// as far as they agree.
    fn complete(&mut self) {
        let found = self.completions();
        let text = match found.as_slice() {
            [] => return,
            [one] => format!("/{one} "),
            [first, rest @ ..] => {
                let shared = rest.iter().fold(first.len(), |n, c| {
                    first
                        .bytes()
                        .zip(c.bytes())
                        .take(n)
                        .take_while(|(a, b)| a == b)
                        .count()
                });
                let shared = first.floor_char_boundary(shared);
                format!("/{}", &first[..shared])
            }
        };
        self.caret = text.len();
        self.text = text;
    }
}

/// Where the character starts that covers `column` (as the pane draws it)
/// on the line starting at `start`, or that line's end.
fn column_in(text: &str, start: usize, column: usize) -> usize {
    let line = first_line(&text[start..]);
    let mut end = 0;
    for (i, cluster) in line.grapheme_indices(true) {
        end += draw::columns(cluster, end);
        if end > column {
            return start + i;
        }
    }
    start + line.len()
}

/// `text` to the end of its first line: up to its newline, and the CR
/// before that newline left out too (the two are one character).
fn first_line(text: &str) -> &str {
    match text.split_once('\n') {
        Some((line, _)) => line.strip_suffix('\r').unwrap_or(line),
        None => text,
    }
}

/// `at`, or where the character ends that `at` falls inside.
fn cluster_end(text: &str, at: usize) -> usize {
    text[..at]
        .grapheme_indices(true)
        .next_back()
        .map_or(at, |(start, _)| {
            text[start..]
                .graphemes(true)
                .next()
                .map_or(at, |c| start + c.len())
        })
}

#[cfg(test)]
mod tests;
