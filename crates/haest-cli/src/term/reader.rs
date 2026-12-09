//! Who reads the terminal: the prompt, or one approval ask at a time, in
//! one process and at `haest attach` alike (PLAN D93, D94). An ask waits
//! for the reader there: an open prompt that wakes gives way to it at once
//! ([`Reader::wanted`]); one in a history search (Ctrl+R) keeps reading,
//! and the ask is said to wait for Enter there.

use std::{
    io,
    pin::pin,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use tokio::sync::{MutexGuard, watch};

use super::Term;
use crate::render::AT_ENTER;

/// How often an approval ask that waits for an open prompt to give way
/// looks whether it is held in a history search, which keeps it until the
/// search ends ([`Reader::for_ask`]). Only a search keeps the read: a
/// give-way slow to come (a loaded machine) is waited out.
const SEARCH_LOOK: Duration = Duration::from_millis(500);

/// What a Ctrl+C does with the input typed at the terminal and not read
/// yet ([`Reader::interrupted`]), given the reader.
///
/// A boxed closure: the term layer cannot name the line prompt's type
/// (`prompt` sits above `term`), and the hook it registers holds the
/// prompt's state. `Send + Sync`: the signal watch runs it from its own
/// task while the prompt lives on another.
pub(crate) type TypedAheadHook = Box<dyn Fn(&Reader) -> io::Result<()> + Send + Sync>;

/// The terminal's one reader at a time, and the approval asks that want it.
#[derive(Default)]
pub(crate) struct Reader {
    /// Held by whoever reads stdin: the prompt, or one approval ask.
    stdin: tokio::sync::Mutex<()>,
    /// How many approval asks wait for the terminal ([`Self::for_ask`]):
    /// an open prompt that wakes gives way to them ([`Self::wanted`]).
    wanted: watch::Sender<usize>,
    /// What a Ctrl+C does with what was typed ahead: the line prompt's,
    /// once it keeps it.
    typed_ahead: Mutex<Option<TypedAheadHook>>,
}

/// An approval ask that waits for the terminal, until it has it or gives up.
struct Wanting<'a>(&'a watch::Sender<usize>);

impl<'a> Wanting<'a> {
    fn new(wanted: &'a watch::Sender<usize>) -> Self {
        wanted.send_modify(|n| *n += 1);
        Self(wanted)
    }
}

impl Drop for Wanting<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

impl Reader {
    /// From now on a Ctrl+C does `hook` with what was typed ahead (None:
    /// nothing, and the terminal drops it with the signal as ever).
    pub(crate) fn keep_typed_ahead(&self, hook: Option<TypedAheadHook>) {
        *self
            .typed_ahead
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = hook;
    }

    /// A Ctrl+C came: what was typed ahead is dealt with now, before
    /// anything it stops ends and a prompt opens again on the terminal.
    ///
    /// # Errors
    ///
    /// When the terminal could not be read.
    pub(crate) fn interrupted(&self) -> io::Result<()> {
        let hook = self
            .typed_ahead
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        hook.as_ref().map_or(Ok(()), |hook| hook(self))
    }

    /// Held by whoever reads stdin; the prompt takes it for each read.
    pub(crate) fn stdin(&self) -> &tokio::sync::Mutex<()> {
        &self.stdin
    }

    /// Resolves once an approval ask waits for the terminal
    /// ([`Self::for_ask`]): an open prompt that wakes gives way.
    pub(crate) async fn wanted(&self) {
        let _ = self.wanted.subscribe().wait_for(|n| *n > 0).await;
    }

    /// The terminal, for the approval ask `what` (its text, as said): at
    /// once when nobody reads it, else once its reader lets go, the ask
    /// said (`say`) to wait where `term` knows why
    /// ([`Renderer::ask_waits`](crate::render::Renderer::ask_waits)).
    /// Meanwhile it is wanted: an open prompt that wakes gives way to it
    /// ([`Self::wanted`]), so it is asked with no key pressed. One held in
    /// a history search keeps reading, and the ask is said to wait for
    /// Enter there.
    pub(crate) async fn for_ask(
        &self,
        term: &Mutex<Term>,
        what: &str,
        say: impl Fn(&str),
    ) -> MutexGuard<'_, ()> {
        if let Ok(free) = self.stdin.try_lock() {
            return free;
        }
        // Wanted before the reader is looked at: a prompt that opens after
        // the look sees it wanted.
        let _wanting = Wanting::new(&self.wanted);
        let waits = term.lock().unwrap().ask_waits();
        if let Some(when) = waits {
            say(&format!("{what} -- {when}."));
            return self.stdin.lock().await;
        }
        // One wait, kept in line: the prompt's next read asks after it.
        let mut free = pin!(self.stdin.lock());
        loop {
            tokio::select! {
                guard = &mut free => return guard,
                () = tokio::time::sleep(SEARCH_LOOK) => {}
            }
            if term.lock().unwrap().keep_reading() {
                say(&format!("{what} -- {AT_ENTER}."));
                return free.await;
            }
        }
    }
}
