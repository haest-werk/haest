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
//! rustyline calls on its own thread as it draws, raises it there
//! ([`GiveUp`]). rustyline calls the highlighter only with its colors on,
//! which `NO_COLOR` turns off, so they are forced on and [`Accent`] draws
//! no color itself where none shows. The highlighter and the hinter, which
//! see every key, keep the line as it stands: rustyline drops it with the
//! read.

mod give_up;
mod kept;
mod typed_ahead;

use std::{
    borrow::Cow,
    io::IsTerminal,
    path::Path,
    sync::{Arc, Mutex, mpsc::Sender},
};

use haest::wire::GivenBack;
use rustyline::{
    ColorMode, Config, Context, Editor, ExternalPrinter, Helper,
    completion::Completer,
    error::ReadlineError,
    highlight::{CmdKind, Highlighter},
    hint::Hinter,
    history::DefaultHistory,
    validate::Validator,
};
use tokio::task::JoinError;

use self::give_up::DRAW_AGAIN;
pub(crate) use self::give_up::GiveUp;
use self::kept::{Kept, given_back_into, typed_ahead_into};
use self::typed_ahead::{Queued, TypedAhead, queued_line};
use crate::{
    history,
    markdown::{self, Line, Span, Style},
    modes, palette,
    render::{Above, PROMPT},
    term::{Term, TermUi},
};

/// rustyline's editor, its prompt in the accent.
type LineEditor = Editor<Accent, DefaultHistory>;

/// The line prompt's `❯` in the accent, as the human's turn and the
/// composer draw it; as it is where no color shows (`color` false:
/// `NO_COLOR`, or stdout is no terminal). rustyline measures the prompt as
/// it is. It also sees the line as it is drawn, and whether rustyline
/// draws the line prompt or a prompt of its own (a history search's), for a
/// read that gives way ([`GiveUp`]).
struct Accent {
    color: bool,
    give_up: Arc<GiveUp>,
}

impl Highlighter for Accent {
    /// `default` is false for a prompt rustyline draws of its own: a history
    /// search's (Ctrl+R), or a count's (Alt+digit), drawn before the line at
    /// every draw. It prints nothing above either until it ends.
    fn highlight_prompt<'b, 's: 'b, 'p: 'b>(
        &'s self,
        prompt: &'p str,
        default: bool,
    ) -> Cow<'b, str> {
        self.give_up.searching(!default);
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

/// Where a line goes while the prompt waits: rustyline prints it above the
/// prompt and redraws the half-typed line below. A thread of its own, since a
/// print may wait on the editor. None when the terminal cannot (lines then go
/// to stderr as ever).
fn above_prompt(editor: &mut LineEditor, give_up: Arc<GiveUp>) -> Option<Sender<String>> {
    let printer = editor.create_external_printer().ok()?;
    Some(printing(printer, give_up))
}

/// Where a line goes to reach `printer`, each ending its row, on a thread
/// of its own until the channel closes or a print fails. A read asked to
/// give way ([`GiveUp::ask`]) does so only once the lines sent before are
/// drawn, at the draw one more print makes: none is left in rustyline for
/// its next read, under what comes next (review M2).
fn printing(
    mut printer: impl ExternalPrinter + Send + 'static,
    give_up: Arc<GiveUp>,
) -> Sender<String> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in rx {
            let asks = line == DRAW_AGAIN;
            if printer.print(row(line)).is_err() {
                break;
            }
            let again = asks && give_up.lines_before_drawn();
            if again && printer.print(row(DRAW_AGAIN.to_owned())).is_err() {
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
    /// A line taken before rustyline drew anything (typed ahead): the
    /// prompt took no rows, so closing erases none.
    Taken(String),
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
    /// read opens on it. With what came back unread ([`Self::give_back`])
    /// and what was typed ahead ([`TypedAhead`]).
    kept: Arc<Kept>,
    /// Lines typed ahead given back at a Ctrl+C, when asked ([`Self::new`]).
    typed_ahead: Option<TypedAhead>,
    /// Where the texts the conversation gave back unread go in `kept`.
    given_back: Mutex<GivenBack>,
}

impl LinePrompt {
    /// A line editor with the lines in `history` (if any) under the arrow
    /// keys, its prompt in the accent where `color` and stdout is a
    /// terminal. rustyline's colors are forced on whatever `NO_COLOR` says:
    /// it calls the highlighter, which a read that gives way needs, only
    /// with them on ([`GiveUp`]); [`Accent`] draws none where none shows.
    /// With `typed_ahead`, lines typed at its terminal while no read is
    /// open (a turn runs) survive a Ctrl+C there, and the next read opens
    /// on them, unrun ([`TypedAhead`]); nothing where stdin is no terminal.
    pub(super) fn new(
        history: Option<&Path>,
        color: bool,
        typed_ahead: Option<Arc<TermUi>>,
    ) -> rustyline::Result<Self> {
        let give_up = Arc::new(GiveUp::default());
        let config = Config::builder().color_mode(ColorMode::Forced).build();
        let mut editor = LineEditor::with_config(config)?;
        editor.set_helper(Some(Accent {
            color: color && std::io::stdout().is_terminal(),
            give_up: give_up.clone(),
        }));
        if let Some(history) = history {
            let _ = editor.load_history(history);
        }
        let above = above_prompt(&mut editor, give_up.clone());
        let kept = Arc::<Kept>::default();
        let typed_ahead = typed_ahead.and_then(|ui| TypedAhead::keep(ui, kept.clone()));
        Ok(Self {
            editor: Arc::new(Mutex::new(editor)),
            above,
            pastes: modes::KeptPastes::new(),
            added: Mutex::default(),
            give_up,
            kept,
            typed_ahead,
            given_back: Mutex::default(),
        })
    }

    /// A read gives way when asked: rustyline prints above its prompt here
    /// (stdin and stdout are terminals, and `TERM` is not one it leaves
    /// alone: dumb, cons25, emacs), the one place it can be made to draw.
    pub(super) fn gives_way(&self) -> bool {
        self.above.is_some()
    }

    /// The next line the human types, or None once `stop` ends first where
    /// the read gives way ([`Self::gives_way`]): the rows the prompt took
    /// are erased, and the next read opens on the line as it stood. `term`
    /// prints above the prompt while it is open, and asks the read to give
    /// way (`Renderer::give_way`).
    pub(super) async fn read_until(
        &self,
        term: &Mutex<Term>,
        stop: impl Future<Output = ()>,
    ) -> anyhow::Result<Option<rustyline::Result<String>>> {
        let above = (self.above.clone()).map(|printer| Above::new(printer, self.give_up.clone()));
        // Armed before the prompt opens: `term` may ask it to give way as
        // it opens, on a turn drawn as running (`Renderer::prompt_opens`).
        self.give_up.arm();
        term.lock().unwrap().prompt_opens(above);
        let read = self.read(term, stop).await;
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
            Ok(Read::Taken(line)) => {
                term.prompt_closes_undrawn(&line);
                Ok(Some(Ok(line)))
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
    /// last one gave way on; once `stop` ends first, `term` asks it to give
    /// way.
    async fn read(
        &self,
        term: &Mutex<Term>,
        stop: impl Future<Output = ()>,
    ) -> Result<Read, JoinError> {
        let mut initial = self.kept.lock().unwrap().take();
        // Nothing kept, at a terminal: a line already typed there is
        // taken first, byte by byte to its Enter, so rustyline's read
        // never drains (and drops) what follows it (T76). A part typed
        // so far opens the read, as a kept line does.
        if initial.is_none() && self.typed_ahead.is_some() {
            match queued_line(libc::STDIN_FILENO) {
                Some(Queued::Line(line)) => return Ok(Read::Taken(line)),
                Some(Queued::Partial(text)) => {
                    let at = text.len();
                    initial = Some((text, at));
                }
                None => {}
            }
        }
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
            Some(_) => tokio::select! {
                line = &mut reading => line?,
                () = stop => {
                    term.lock().unwrap().give_way();
                    reading.await?
                }
            },
            None => reading.await?,
        };
        Ok(match line {
            // Interrupted by the SIGINT it was asked for (Ctrl+C at the
            // prompt is a key, never the signal: the terminal is raw).
            Err(ReadlineError::Interrupted) if self.give_up.gave_way() => {
                let typed = self.give_up.typed();
                let line = typed.0.clone();
                *self.kept.lock().unwrap() = Some(typed);
                Read::GaveWay(line)
            }
            line => Read::Line(line),
        })
    }

    /// `text`, sent as the `sent`th turn and given back unread, opens the
    /// next read: in front of what a read that gave way kept, among the
    /// texts given back before it in the order sent ([`GivenBack`]), the
    /// cursor where that left it.
    pub(super) fn give_back(&self, sent: u64, text: &str) {
        given_back_into(&self.kept, &self.given_back, sent, text);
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
