//! The prompt: one line at a time, with history (the arrow keys) kept in a
//! file, and while it waits for the line, whatever the stream shows lands
//! ABOVE it, never inside what the human is typing. It is rustyline's line
//! editor (`prompt/line.rs`), or with `ui = "tui"` the pane's composer
//! (`tui.rs`), which reads the same way. Either gives a read up for a turn
//! that starts by itself (`wake_on_arrival`, PLAN D93), keeping what was
//! typed. The conversation's own REPL and `haest attach` both read from it.

mod line;

use std::{
    path::Path,
    pin::pin,
    sync::{Arc, Mutex},
    task::Poll,
};

use haest::wire::Level;
use rustyline::error::ReadlineError;

pub(crate) use self::line::GiveUp;
use self::line::LinePrompt;
use crate::{
    term::{Term, TermUi},
    tui::{Tui, Typed},
};

/// The prompt's line editor, and where a line goes while it waits for one.
pub(crate) enum Prompt {
    Line(LinePrompt),
    Pane(Tui),
}

impl Prompt {
    /// The pane's composer when `pane` (and it can start), else the line
    /// editor, its prompt in the accent unless `NO_COLOR`; a pane that
    /// cannot start says why on `term`. `history`: the lines under the
    /// arrow keys.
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
        LinePrompt::new(history, color).map(Self::Line)
    }

    /// A read gives way for a turn that starts by itself
    /// ([`Self::read_until`]): always in the pane; at the line prompt where
    /// rustyline prints above it (in and out are terminals).
    pub(crate) fn gives_way(&self) -> bool {
        match self {
            Self::Line(line) => line.gives_way(),
            Self::Pane(_) => true,
        }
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

    /// [`Self::read`], or None once `stop` ends first, where the read
    /// gives way ([`Self::gives_way`]): it is withdrawn then, and what was
    /// typed waits for the next read (in the pane, a line given as it was
    /// withdrawn waits too). A `stop` already ended opens no prompt.
    pub(crate) async fn read_until(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
        stop: impl Future<Output = ()>,
    ) -> anyhow::Result<Option<rustyline::Result<String>>> {
        let terminal = stdin.lock().await;
        let mut stop = pin!(stop);
        let stopped = std::future::poll_fn(|cx| Poll::Ready(stop.as_mut().poll(cx).is_ready()));
        if stopped.await && self.gives_way() {
            return Ok(None);
        }
        let line = match self {
            Self::Line(line) => line.read_until(term, stop).await?,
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
                        Some(Ok(line))
                    }
                    Some(Typed::Interrupted) => Some(Err(ReadlineError::Interrupted)),
                    Some(Typed::Eof) => Some(Err(ReadlineError::Eof)),
                    None => None,
                }
            }
        };
        drop(terminal);
        Ok(line)
    }

    /// The slash commands Tab completes in the pane, without their `/`.
    pub(crate) fn commands(&self, commands: Vec<String>) {
        if let Self::Pane(tui) = self {
            tui.commands(commands);
        }
    }

    /// `text`, sent from this prompt as its `sent`th turn (any number that
    /// grows with each turn sent) and given back unread by the conversation
    /// (the human stopped before a turn read it), back where the human
    /// types: the next read opens on it, in front of what they typed since,
    /// among the texts given back before it in the order they were sent
    /// ([`GivenBack`](haest::wire::GivenBack)). Nothing is sent.
    pub(crate) fn give_back(&self, sent: u64, text: &str) {
        match self {
            Self::Line(prompt) => prompt.give_back(sent, text),
            Self::Pane(tui) => tui.give_back(sent, text),
        }
    }

    /// Lines typed at `ui`'s terminal while a turn runs come back where the
    /// human types at a Ctrl+C that stops it, unrun, after what they typed
    /// before. The line prompt's: the pane reads every key itself and
    /// gives its own back (`App::typed_back`).
    pub(crate) fn keep_typed_ahead(&self, ui: Arc<TermUi>) {
        if let Self::Line(prompt) = self {
            prompt.keep_typed_ahead(ui);
        }
    }

    /// `line` in the history, for the arrow keys, unless its rules skip it
    /// (the line before it again).
    pub(crate) fn remember(&self, line: &str) {
        match self {
            Self::Line(prompt) => prompt.remember(line),
            Self::Pane(tui) => tui.remember(line),
        }
    }

    /// The lines added since the last save merged into the history `file`
    /// (its dir made if need be), for the next prompt of any haest.
    pub(crate) fn save(&self, file: &Path) {
        match self {
            Self::Line(prompt) => prompt.save(file),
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
