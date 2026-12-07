//! The line prompt: rustyline's editor, its `❯` in the accent, the history
//! under the arrow keys, and while it reads, lines printed above it. With
//! `wake_on_arrival` (PLAN D93) it gives a read up for a turn that starts
//! by itself, and the next read opens on the line as it stood.
//!
//! rustyline 19 has no call that ends a read from outside. Its one way in
//! is SIGINT: while it reads at a terminal its own handler has the signal
//! (`tty/unix.rs`, `Sig`, installed before the read's first draw), and the
//! signal ends the read as Ctrl+C does (`Err(Interrupted)`, the cursor at
//! the line's end and the row ended). Raised from any other thread, it
//! could land just after the read ended, when tokio's handler is back and
//! stops the turn that just started (`run/interrupts.rs`). So it is raised
//! from inside the read: asked to give up, the prompt has rustyline draw
//! again (a print above it that moves nothing), and the highlighter, which
//! rustyline calls on its own thread as it draws, raises it there. The
//! highlighter and the hinter, which see every key, keep the line as it
//! stands: rustyline drops it with the read.

use std::{
    borrow::Cow,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
};

use rustyline::{
    Context, Editor, ExternalPrinter, Helper,
    completion::Completer,
    error::ReadlineError,
    highlight::{CmdKind, Highlighter},
    hint::Hinter,
    history::DefaultHistory,
    validate::Validator,
};
use tokio::task::JoinError;

use crate::{
    history,
    markdown::{self, Line, Span, Style},
    modes, palette,
    render::PROMPT,
    term::Term,
};

/// rustyline's editor, its prompt in the accent.
type LineEditor = Editor<Accent, DefaultHistory>;

/// The line prompt's `❯` in the accent, as the human's turn and the
/// composer draw it; as it is with `NO_COLOR` (`color` false). rustyline
/// asks for it only at a terminal that shows color, and measures the
/// prompt as it is. It also sees the line as it is drawn, for a read that
/// gives way ([`GiveUp`]).
struct Accent {
    color: bool,
    give_up: Arc<GiveUp>,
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

    fn highlight<'l>(&self, line: &'l str, pos: usize) -> Cow<'l, str> {
        self.give_up.drawn(line, pos);
        Cow::Borrowed(line)
    }

    fn highlight_char(&self, line: &str, pos: usize, _: CmdKind) -> bool {
        self.give_up.keep(line, pos);
        false
    }
}

impl Completer for Accent {
    type Candidate = String;
}

impl Hinter for Accent {
    type Hint = String;

    fn hint(&self, line: &str, pos: usize, _: &Context<'_>) -> Option<String> {
        self.give_up.keep(line, pos);
        None
    }
}

impl Validator for Accent {}

impl Helper for Accent {}

/// What makes rustyline draw the prompt again without moving it: up a row
/// from the prompt's first, and [`row`] ends that row, back on it.
const DRAW_AGAIN: &str = "\x1b[A";

/// A read asked to give way, from the outside in ([`LinePrompt::read`]):
/// shared by the prompt, which asks, and the highlighter on rustyline's
/// thread, which raises SIGINT for it.
#[derive(Default)]
struct GiveUp {
    /// The read is to give way.
    asked: AtomicBool,
    /// SIGINT was raised for it: an `Interrupted` read gave way.
    raised: AtomicBool,
    /// The line as rustyline last saw it, and the cursor's byte in it.
    typed: Mutex<(String, usize)>,
}

impl GiveUp {
    /// A read starts: nothing asked, nothing typed.
    fn arm(&self) {
        self.asked.store(false, Ordering::SeqCst);
        self.raised.store(false, Ordering::SeqCst);
        *self.typed.lock().unwrap() = Default::default();
    }

    /// The read is to give way: rustyline is made to draw (`above`, its
    /// printer), and its highlighter raises SIGINT as it does. A read not
    /// drawn yet raises it at its first draw.
    fn ask(&self, above: &Sender<String>) {
        self.asked.store(true, Ordering::SeqCst);
        let _ = above.send(DRAW_AGAIN.to_owned());
    }

    /// rustyline's line is `line`, its cursor at byte `at`.
    fn keep(&self, line: &str, at: usize) {
        let mut typed = self.typed.lock().unwrap();
        if typed.0 != line {
            line.clone_into(&mut typed.0);
        }
        typed.1 = at;
    }

    /// rustyline draws `line`, its cursor at byte `at`: on its own thread,
    /// in the read, so its own handler has SIGINT (rustyline installs it
    /// before the first draw and drops it after the last; it draws through
    /// the highlighter only where stdout is a terminal, the one place it
    /// installs it). Raised once a read: the read gives way.
    fn drawn(&self, line: &str, at: usize) {
        self.keep(line, at);
        if self.asked.load(Ordering::SeqCst) && !self.raised.swap(true, Ordering::SeqCst) {
            raise_sigint();
        }
    }

    /// The line as rustyline last saw it, and the cursor's byte in it.
    fn typed(&self) -> (String, usize) {
        std::mem::take(&mut *self.typed.lock().unwrap())
    }
}

/// SIGINT to this thread ([`GiveUp::drawn`]).
fn raise_sigint() {
    #[expect(unsafe_code, reason = "raise(3): rustyline ends a read only on SIGINT")]
    // SAFETY: no memory is passed. Called only while rustyline draws its
    // read, when SIGINT's handler is rustyline's, which writes a byte to
    // its own pipe and returns.
    unsafe {
        libc::raise(libc::SIGINT);
    }
}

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

/// How a read ended.
enum Read {
    /// The human gave a line, or none (Ctrl+C, Ctrl+D, the input ended).
    Line(rustyline::Result<String>),
    /// It gave way, on this line.
    GaveWay(String),
}

/// The line prompt.
pub(crate) struct LinePrompt {
    editor: Arc<Mutex<LineEditor>>,
    above: Option<Sender<String>>,
    /// Bracketed paste, kept on between prompts.
    pastes: modes::KeptPastes,
    /// The lines the history took since it was saved, for `save` to merge
    /// into the file. A `Mutex`: `remember` and `save` take `&self`.
    added: Mutex<Vec<String>>,
    give_up: Arc<GiveUp>,
    /// The line a read gave way on, and the cursor's byte in it: the next
    /// read opens on it.
    kept: Mutex<Option<(String, usize)>>,
}

impl LinePrompt {
    /// A line editor with the lines in `history` (if any) under the arrow
    /// keys, its prompt in the accent where `color`.
    pub(super) fn new(history: Option<&Path>, color: bool) -> rustyline::Result<Self> {
        let give_up = Arc::new(GiveUp::default());
        let mut editor = LineEditor::new()?;
        editor.set_helper(Some(Accent {
            color,
            give_up: give_up.clone(),
        }));
        if let Some(history) = history {
            let _ = editor.load_history(history);
        }
        let above = above_prompt(&mut editor);
        Ok(Self {
            editor: Arc::new(Mutex::new(editor)),
            above,
            pastes: modes::KeptPastes::new(),
            added: Mutex::default(),
            give_up,
            kept: Mutex::default(),
        })
    }

    /// A read gives way when asked: rustyline prints above its prompt here
    /// (in and out are terminals), the one place it can be made to draw.
    pub(super) fn gives_way(&self) -> bool {
        self.above.is_some()
    }

    /// The next line the human types, or None once `stop` ends first where
    /// the read gives way ([`Self::gives_way`]): the rows the prompt took
    /// are erased, and the next read opens on the line as it stood. `term`
    /// prints above the prompt while it is open.
    pub(super) async fn read_until(
        &self,
        term: &Mutex<Term>,
        stop: impl Future<Output = ()>,
    ) -> anyhow::Result<Option<rustyline::Result<String>>> {
        term.lock().unwrap().prompt_opens(self.above.clone());
        let read = self.read(stop).await;
        let mut term = term.lock().unwrap();
        let line = match read {
            Ok(Read::Line(line)) => {
                term.prompt_closes(line.as_deref().ok());
                Ok(Some(line))
            }
            Ok(Read::GaveWay(line)) => {
                term.prompt_gives_way(&line);
                Ok(None)
            }
            Err(e) => {
                term.prompt_closes(None);
                Err(e)
            }
        };
        drop(term);
        self.pastes.restore();
        Ok(line?)
    }

    /// rustyline's read, on a thread of its own, opened on the line the
    /// last one gave way on; once `stop` ends first, asked to give way.
    async fn read(&self, stop: impl Future<Output = ()>) -> Result<Read, JoinError> {
        let initial = self.kept.lock().unwrap().take();
        self.give_up.arm();
        let editor = self.editor.clone();
        let mut reading = tokio::task::spawn_blocking(move || {
            let mut editor = editor.lock().unwrap();
            match &initial {
                Some((line, at)) => {
                    let (left, right) = line.split_at_checked(*at).unwrap_or((line, ""));
                    editor.readline_with_initial(PROMPT, (left, right))
                }
                None => editor.readline(PROMPT),
            }
        });
        let line = match &self.above {
            Some(above) => tokio::select! {
                line = &mut reading => line?,
                () = stop => {
                    self.give_up.ask(above);
                    reading.await?
                }
            },
            None => reading.await?,
        };
        Ok(match line {
            // Interrupted by the SIGINT it was asked for (Ctrl+C at the
            // prompt is a key, never the signal: the terminal is raw).
            Err(ReadlineError::Interrupted) if self.give_up.raised.load(Ordering::SeqCst) => {
                let typed = self.give_up.typed();
                let line = typed.0.clone();
                *self.kept.lock().unwrap() = Some(typed);
                Read::GaveWay(line)
            }
            line => Read::Line(line),
        })
    }

    /// `line` in the history, for the arrow keys, unless its rules skip it
    /// (the line before it again).
    pub(super) fn remember(&self, line: &str) {
        let added = (self.editor.lock().unwrap().add_history_entry(line)).unwrap_or(false);
        if added {
            self.added.lock().unwrap().push(line.to_owned());
        }
    }

    /// The lines added since the last save merged into the history `file`.
    pub(super) fn save(&self, file: &Path) {
        let _ = history::save(&mut self.added.lock().unwrap(), file);
    }
}

#[cfg(test)]
mod tests;
