//! The prompt: one line at a time, with history (the arrow keys) kept in a
//! file, and while it waits for the line, whatever the stream shows lands
//! ABOVE it, never inside what the human is typing. It is rustyline's line
//! editor, or with `ui = "tui"` the pane's composer (`tui.rs`), which reads
//! the same way. The conversation's own REPL and `haest attach` both read
//! from it.

use std::{
    borrow::Cow,
    path::Path,
    sync::{Arc, Mutex, mpsc::Sender},
};

use haest::wire::Level;
use rustyline::{
    Editor, ExternalPrinter, Helper, completion::Completer, error::ReadlineError,
    highlight::Highlighter, hint::Hinter, history::DefaultHistory, validate::Validator,
};

use crate::{
    history,
    markdown::{self, Line, Span, Style},
    modes, palette,
    render::PROMPT,
    term::Term,
    tui::{Tui, Typed},
};

/// rustyline's editor, its prompt in the accent.
type LineEditor = Editor<Accent, DefaultHistory>;

/// The line prompt's `❯` in the accent, as the human's turn and the
/// composer draw it; as it is with `NO_COLOR` (`color` false). rustyline
/// asks for it only at a terminal that shows color, and measures the
/// prompt as it is.
pub(crate) struct Accent {
    color: bool,
}

impl Highlighter for Accent {
    fn highlight_prompt<'b, 's: 'b, 'p: 'b>(&'s self, prompt: &'p str, _: bool) -> Cow<'b, str> {
        if !self.color {
            return Cow::Borrowed(prompt);
        }
        let accent = Style::fg(palette::current().accent);
        Cow::Owned(markdown::ansi(
            &Line::from(vec![Span::styled(prompt, accent)]),
            false,
        ))
    }
}

impl Completer for Accent {
    type Candidate = String;
}

impl Hinter for Accent {
    type Hint = String;
}

impl Validator for Accent {}

impl Helper for Accent {}

/// Where a line goes while the prompt waits: rustyline prints it above the
/// prompt and redraws the half-typed line below. A thread of its own, since a
/// print may wait on the editor. None when the terminal cannot (lines then go
/// to stderr as ever).
fn above_prompt(editor: &mut LineEditor) -> Option<Sender<String>> {
    editor.create_external_printer().ok().map(printing)
}

/// Where a line goes to reach `printer`, each ending its row, on a thread
/// of its own until the channel closes or a print fails.
fn printing(mut printer: impl ExternalPrinter + Send + 'static) -> Sender<String> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            if printer.print(row(line)).is_err() {
                break;
            }
        }
    });
    tx
}

/// `line` as the printer is handed it: ending its row. rustyline writes a
/// line as it is until the editor has the terminal in raw mode, and only
/// then ends the row itself (a line it is handed ended, it leaves so); one
/// printed in between would stay open, and the prompt's first draw would
/// write over it.
fn row(mut line: String) -> String {
    if !line.ends_with('\n') {
        line.push('\n');
    }
    line
}

/// The prompt's line editor, and where a line goes while it waits for one.
pub(crate) enum Prompt {
    Line {
        editor: Arc<Mutex<LineEditor>>,
        above: Option<Sender<String>>,
        /// Bracketed paste, kept on between prompts.
        pastes: modes::KeptPastes,
        /// The lines the history took since it was saved, for `save` to
        /// merge into the file. A `Mutex`: `remember` and `save` take `&self`.
        added: Mutex<Vec<String>>,
    },
    Pane(Tui),
}

impl Prompt {
    /// A line editor with the lines in `history` (if any) under the arrow
    /// keys, its prompt in the accent where `color`.
    pub(crate) fn new(history: Option<&Path>, color: bool) -> rustyline::Result<Self> {
        let mut editor = LineEditor::new()?;
        editor.set_helper(Some(Accent { color }));
        if let Some(history) = history {
            let _ = editor.load_history(history);
        }
        let above = above_prompt(&mut editor);
        Ok(Self::Line {
            editor: Arc::new(Mutex::new(editor)),
            above,
            pastes: modes::KeptPastes::new(),
            added: Mutex::default(),
        })
    }

    /// The pane's composer when `pane` (and it can start), else the line
    /// editor; a pane that cannot start says why on `term`.
    pub(crate) fn open(
        term: &Arc<Mutex<Term>>,
        history: Option<&Path>,
        pane: bool,
    ) -> rustyline::Result<Self> {
        if pane {
            match Tui::start(term, history) {
                Ok(tui) => return Ok(Self::Pane(tui)),
                Err(e) => term.lock().unwrap().notice(
                    Level::Warning,
                    &format!("ui = tui: the pane could not start ({e}), so haest draws lines"),
                ),
            }
        }
        let color = !term.lock().unwrap().no_color();
        Self::new(history, color)
    }

    /// The next line the human types. The terminal is the prompt's
    /// meanwhile (`stdin`: whoever else reads it waits for the prompt to
    /// return), and a line `term` prints now lands above it.
    pub(crate) async fn read(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
    ) -> anyhow::Result<rustyline::Result<String>> {
        let line = self.read_until(term, stdin, std::future::pending()).await?;
        // A stop that never ends never withdraws the read.
        Ok(line.unwrap_or(Err(ReadlineError::Interrupted)))
    }

    /// [`Self::read`], or None once `stop` ends first: in the pane, the
    /// read is withdrawn then, and the composer keeps what was typed (a
    /// line given as it was withdrawn waits for the next read). The line
    /// editor cannot give up a read (rustyline owns the terminal until
    /// Enter), so it never stops for `stop`.
    pub(crate) async fn read_until(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
        stop: impl Future<Output = ()>,
    ) -> anyhow::Result<Option<rustyline::Result<String>>> {
        let terminal = stdin.lock().await;
        let line = match self {
            Self::Line {
                editor,
                above,
                pastes,
                ..
            } => {
                term.lock().unwrap().prompt_opens(above.clone());
                let editor = editor.clone();
                let line =
                    tokio::task::spawn_blocking(move || editor.lock().unwrap().readline(PROMPT))
                        .await;
                let typed = match &line {
                    Ok(Ok(line)) => Some(line.as_str()),
                    _ => None,
                };
                term.lock().unwrap().prompt_closes(typed);
                pastes.restore();
                line?
            }
            Self::Pane(tui) => {
                term.lock().unwrap().set_reading(true);
                let typed = tui.read_until(stop).await;
                let mut term = term.lock().unwrap();
                term.set_reading(false);
                match typed {
                    Some(Typed::Line(line)) => {
                        if !line.trim().is_empty() {
                            term.echo(&line);
                        }
                        Ok(line)
                    }
                    Some(Typed::Interrupted) => Err(ReadlineError::Interrupted),
                    Some(Typed::Eof) => Err(ReadlineError::Eof),
                    None => return Ok(None),
                }
            }
        };
        drop(terminal);
        Ok(Some(line))
    }

    /// The slash commands Tab completes in the pane, without their `/`.
    pub(crate) fn commands(&self, commands: Vec<String>) {
        if let Self::Pane(tui) = self {
            tui.commands(commands);
        }
    }

    /// `line` in the history, for the arrow keys, unless its rules skip it
    /// (the line before it again).
    pub(crate) fn remember(&self, line: &str) {
        match self {
            Self::Line { editor, added, .. } => {
                if editor
                    .lock()
                    .unwrap()
                    .add_history_entry(line)
                    .unwrap_or(false)
                {
                    added.lock().unwrap().push(line.to_owned());
                }
            }
            Self::Pane(tui) => tui.remember(line),
        }
    }

    /// The lines added since the last save merged into the history `file`
    /// (its dir made if need be), for the next prompt of any haest.
    pub(crate) fn save(&self, file: &Path) {
        match self {
            Self::Line { added, .. } => {
                let _ = history::save(&mut added.lock().unwrap(), file);
            }
            Self::Pane(tui) => tui.save(file),
        }
    }

    /// The prompt is done: the pane leaves the screen, and lines are
    /// written as lines again.
    pub(crate) async fn close(self) {
        if let Self::Pane(tui) = self {
            tui.finish().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use rustyline::ExternalPrinter;

    /// A printer that hands on what it is given to print.
    struct Recording(mpsc::Sender<String>);

    impl ExternalPrinter for Recording {
        fn print(&mut self, msg: String) -> rustyline::Result<()> {
            let _ = self.0.send(msg);
            Ok(())
        }
    }

    /// A line sent the moment the prompt opens, before the editor has the
    /// terminal in raw mode, is written as it is (rustyline ends the row
    /// itself only in raw mode): it must reach the printer ending its own
    /// row, or the prompt's first draw writes over it.
    #[test]
    fn a_line_above_the_prompt_ends_its_own_row() {
        let (printed, seen) = mpsc::channel();
        let above = super::printing(Recording(printed));
        for (line, row) in [
            (
                "Left the questions unanswered.",
                "Left the questions unanswered.\n",
            ),
            ("two\nrows", "two\nrows\n"),
            ("ended\n", "ended\n"),
        ] {
            above.send(line.to_owned()).unwrap();
            let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(got, row, "{line:?}");
        }
    }

    /// The line prompt's mark is in the accent where color shows, and as
    /// it is with `NO_COLOR`.
    #[test]
    fn the_prompts_mark_is_in_the_accent_unless_no_color() {
        use super::{Accent, Highlighter, PROMPT};
        let painted = Accent { color: true }.highlight_prompt(PROMPT, true);
        assert!(painted.starts_with("\x1b[36m"), "{painted:?}");
        assert!(painted.contains(PROMPT), "{painted:?}");
        let plain = Accent { color: false }.highlight_prompt(PROMPT, true);
        assert_eq!(plain, PROMPT);
    }
}
