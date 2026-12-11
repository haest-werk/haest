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
    tui::{Steered, Tui, Typed},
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
    /// arrow keys. `typed_ahead`: the line editor's lines typed at that
    /// terminal while a turn runs come back where the human types at a
    /// Ctrl+C that stops it, unrun, after what they typed before (the pane
    /// reads every key itself and gives its own back, `App::typed_back`).
    pub(crate) fn open(
        term: &Arc<Mutex<Term>>,
        history: Option<&Path>,
        pane: bool,
        typed_ahead: Option<Arc<TermUi>>,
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
        LinePrompt::new(history, color, typed_ahead).map(Self::Line)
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
    /// return), and a line `term` prints now lands above it. `opens` runs
    /// as the read opens ([`Self::read_until`]).
    pub(crate) async fn read(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
        opens: impl FnOnce(),
    ) -> anyhow::Result<rustyline::Result<String>> {
        let line = (self.read_until(term, stdin, std::future::pending(), opens)).await?;
        // A stop that never ends never withdraws the read.
        Ok(line.unwrap_or(Err(ReadlineError::Interrupted)))
    }

    /// [`Self::read`], or None once `stop` ends first, where the read
    /// gives way ([`Self::gives_way`]): it is withdrawn then, and what was
    /// typed waits for the next read (in the pane, a line given as it was
    /// withdrawn waits too). A `stop` already ended opens no prompt.
    /// `opens` runs once the terminal is the prompt's, right before the
    /// read starts ([`take_the_terminal`]), and not when no prompt opens.
    pub(crate) async fn read_until(
        &self,
        term: &Mutex<Term>,
        stdin: &tokio::sync::Mutex<()>,
        stop: impl Future<Output = ()>,
        opens: impl FnOnce(),
    ) -> anyhow::Result<Option<rustyline::Result<String>>> {
        let mut stop = pin!(stop);
        let taken = take_the_terminal(stdin, stop.as_mut(), self.gives_way(), opens);
        let Some(terminal) = taken.await else {
            return Ok(None);
        };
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

    /// In the pane, from now on, the lines typed while a turn runs, handed
    /// over as typed, to be sent at once ([`Tui::steered`]); None at the
    /// line prompt, which reads nothing while a turn runs.
    pub(crate) fn steered(&self) -> Option<Steered> {
        match self {
            Self::Line(_) => None,
            Self::Pane(tui) => Some(tui.steered()),
        }
    }

    /// The slash commands Tab completes in the pane, without their `/`.
    pub(crate) fn commands(&self, commands: Vec<String>) {
        if let Self::Pane(tui) = self {
            tui.commands(commands);
        }
    }

    /// `text`, sent from this prompt as its `sent`th turn (any number that
    /// grows with each turn sent) and given back unread by the conversation
    /// (no turn read it: the human stopped first, or its second try also
    /// ended before reading it), back where the human
    /// types: the next read opens on it, in front of what they typed since,
    /// among the texts given back before it in the order they were sent
    /// ([`GivenBack`](haest::wire::GivenBack)). Nothing is sent.
    pub(crate) fn give_back(&self, sent: u64, text: &str) {
        match self {
            Self::Line(prompt) => prompt.give_back(sent, text),
            Self::Pane(tui) => tui.give_back(sent, text),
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

/// The terminal for a read (`stdin`, once whoever reads it now let go),
/// then `opens`, right before the read starts: None, and `opens` not run,
/// when `stop` already ended and the read `gives_way`. What `opens` counts
/// (the human's stops, `repl::handle`) is counted after everything the
/// read waited for, an approval ask that had the terminal included: a stop
/// before then, a Ctrl+C that answered that ask, is not one after the read.
async fn take_the_terminal<'t>(
    stdin: &'t tokio::sync::Mutex<()>,
    mut stop: std::pin::Pin<&mut impl Future<Output = ()>>,
    gives_way: bool,
    opens: impl FnOnce(),
) -> Option<tokio::sync::MutexGuard<'t, ()>> {
    let terminal = stdin.lock().await;
    let stopped = std::future::poll_fn(|cx| Poll::Ready(stop.as_mut().poll(cx).is_ready()));
    if stopped.await && gives_way {
        return None;
    }
    opens();
    Some(terminal)
}

#[cfg(test)]
mod tests;
