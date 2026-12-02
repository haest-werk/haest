//! The prompt's line editor: one line at a time, with history (the arrow
//! keys) kept in a file, and while it waits for the line, whatever the
//! stream shows lands ABOVE it, never inside what the human is typing.
//! The conversation's own REPL and `haest attach` both read from it.

use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc::Sender},
};

use rustyline::{DefaultEditor, ExternalPrinter};

use crate::term::Term;

/// Where a line goes while the prompt waits: rustyline prints it above the
/// prompt and redraws the half-typed line below. A thread of its own, since a
/// print may wait on the editor. None when the terminal cannot (lines then go
/// to stderr as ever).
fn above_prompt(editor: &mut DefaultEditor) -> Option<Sender<String>> {
    let mut printer = editor.create_external_printer().ok()?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            if printer.print(line).is_err() {
                break;
            }
        }
    });
    Some(tx)
}

/// The prompt's line editor, and where a line goes while it waits for one.
pub(crate) struct Prompt {
    editor: Arc<Mutex<DefaultEditor>>,
    above: Option<Sender<String>>,
}

impl Prompt {
    /// A line editor with the lines in `history` (if any) under the arrow
    /// keys.
    pub(crate) fn new(history: Option<&Path>) -> rustyline::Result<Self> {
        let mut editor = DefaultEditor::new()?;
        if let Some(history) = history {
            let _ = editor.load_history(history);
        }
        let above = above_prompt(&mut editor);
        Ok(Self {
            editor: Arc::new(Mutex::new(editor)),
            above,
        })
    }

    /// The next line the human types. The terminal is the prompt's
    /// meanwhile (`stdin`: whoever else reads it waits for the prompt to
    /// return), and a line `term` prints now lands above it.
    pub(crate) async fn read(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
    ) -> anyhow::Result<rustyline::Result<String>> {
        let terminal = stdin.lock().await;
        term.lock().unwrap().set_above(self.above.clone());
        let editor = self.editor.clone();
        let line = tokio::task::spawn_blocking(move || editor.lock().unwrap().readline("> ")).await;
        term.lock().unwrap().set_above(None);
        drop(terminal);
        Ok(line?)
    }

    /// `line` in the history, for the arrow keys.
    pub(crate) fn remember(&self, line: &str) {
        let _ = self.editor.lock().unwrap().add_history_entry(line);
    }

    /// The history into `file` (its dir made if need be), for the next
    /// prompt.
    pub(crate) fn save(&self, file: &Path) {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = self.editor.lock().unwrap().save_history(file);
    }
}
