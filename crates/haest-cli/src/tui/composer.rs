//! The composer: the text the human is writing, several lines when they
//! want (Shift+Enter, Alt+Enter or Ctrl+J), with the line prompt's keys
//! and its history file, and slash commands completed with Tab.

mod draw;

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rustyline::history::{FileHistory, History, SearchDirection};

pub(super) use self::draw::{Layout, PREFIX};

pub(super) struct Composer {
    text: String,
    /// The caret: a byte index into `text`, on a character boundary.
    caret: usize,
    history: FileHistory,
    /// The history entry Up and Down are on; None: the text being written.
    browsing: Option<usize>,
    /// The text being written, kept while Up shows older lines.
    draft: String,
    /// The slash commands Tab completes, without their `/`.
    commands: Vec<String>,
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
            browsing: None,
            draft: String::new(),
            commands: Vec::new(),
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

    /// `line` in the history, for Up.
    pub(super) fn remember(&mut self, line: &str) {
        let _ = self.history.add(line);
    }

    /// The history into `file` (its dir made if need be), as the line
    /// prompt saves it.
    pub(super) fn save(&mut self, file: &Path) {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = self.history.save(file);
    }

    /// `text` at the caret, as typed: a paste's line ends are newlines.
    pub(super) fn insert(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.caret, &text);
        self.caret += text.len();
    }

    /// An editing key: true when it was one.
    pub(super) fn edit(&mut self, key: KeyEvent) -> bool {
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
            _ => return false,
        }
        true
    }

    /// Ctrl+D with text: the character under the caret goes.
    pub(super) fn delete(&mut self) {
        self.cut(self.caret..self.after());
    }

    fn cut(&mut self, range: std::ops::Range<usize>) {
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
    }

    fn before(&self) -> usize {
        self.text[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        self.text[self.caret..]
            .chars()
            .next()
            .map_or(self.caret, |c| self.caret + c.len_utf8())
    }

    fn line_start(&self) -> usize {
        self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.caret..]
            .find('\n')
            .map_or(self.text.len(), |i| self.caret + i)
    }

    /// The start of the word before the caret (spaces before it skipped).
    fn word_before(&self) -> usize {
        let head = self.text[..self.caret].trim_end();
        head.rfind(char::is_whitespace).map_or(0, |i| i + 1)
    }

    /// The end of the word after the caret.
    fn word_after(&self) -> usize {
        let tail = &self.text[self.caret..];
        let start = tail.len() - tail.trim_start().len();
        let word = &tail[start..];
        let end = word.find(char::is_whitespace).unwrap_or(word.len());
        self.caret + start + end
    }

    /// Up: the line above the caret's, or on the first line the history
    /// entry before.
    fn up(&mut self) {
        let start = self.line_start();
        if start > 0 {
            let column = self.text[start..self.caret].chars().count();
            let above = self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1);
            self.caret = column_in(&self.text, above, column);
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
        let end = self.line_end();
        if end < self.text.len() {
            let column = self.text[self.line_start()..self.caret].chars().count();
            self.caret = column_in(&self.text, end + 1, column);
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

/// The byte index `column` characters into the line starting at `start`,
/// or that line's end.
fn column_in(text: &str, start: usize, column: usize) -> usize {
    let line = &text[start..];
    let line = &line[..line.find('\n').unwrap_or(line.len())];
    line.char_indices()
        .nth(column)
        .map_or(start + line.len(), |(i, _)| start + i)
}

#[cfg(test)]
mod tests;
