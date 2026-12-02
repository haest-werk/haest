//! A conversation served to a program instead of a terminal: the session
//! itself, but a line that starts with `/` is a slash command, resolved as
//! haest's own prompt resolves one ([`resolve`]): haest's (`/model`,
//! `/compact`, `/budget`, `/apply`, ...), a mod's, a skill's. Two serve
//! it: a background session on its control socket (a terminal attached
//! there, and `haest ctl send`, type them as at haest's own prompt), and
//! `haest --stdio`, whose parent sends them as a turn's text. What a
//! command says reaches either as notice frames.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest::{
    StopReason, TurnOutcome,
    runtime::Ui,
    session::{Backend, Control, History, Input, Meta, SessionError, Subscription},
    wire::{Answer, Inventory, Snapshot},
};
use tokio_util::sync::CancellationToken;

use crate::{
    commands::{BUILTIN, Outcome, resolve},
    run::Session,
    term::TermUi,
};

/// The session, with slash commands resolved on its way in.
pub(crate) struct SlashBackend {
    session: Session,
    ui: Arc<TermUi>,
    /// What a line that would quit a terminal is told instead: no terminal
    /// is there to quit, and how this conversation ends differs by host.
    no_exit: &'static str,
    /// Stops the slash command that runs, if one does: an interrupt gives
    /// up a command that does not end (a mod's that never answers), as
    /// Ctrl+C does at haest's own prompt.
    running: Mutex<CancellationToken>,
}

impl SlashBackend {
    pub(crate) fn new(session: Session, ui: Arc<TermUi>, no_exit: &'static str) -> Self {
        Self {
            session,
            ui,
            no_exit,
            running: Mutex::new(CancellationToken::new()),
        }
    }

    /// `input` as the conversation takes it: a slash command runs first,
    /// and what it sends on (a skill's body, a mod's prompt, a line no
    /// command knows) is the input then. None: the command was all of it.
    async fn resolved(&self, input: Input) -> Result<Option<Input>, SessionError> {
        if !input.text.trim_start().starts_with('/') {
            return Ok(Some(input));
        }
        let Input { text, origin, .. } = input;
        let stop = CancellationToken::new();
        *self.running.lock().unwrap() = stop.clone();
        let heed = stop.clone();
        let command = self
            .session
            .with(move |rt| Box::pin(async move { resolve(rt, &text, &heed).await }));
        let outcome = tokio::select! {
            outcome = command => outcome?,
            () = stop.cancelled() => {
                self.ui.warn("Stopped the command.");
                return Ok(None);
            }
        };
        Ok(match outcome {
            Outcome::Send(text) => Some(Input::new(text, origin)),
            Outcome::Done => None,
            Outcome::Exit => {
                self.ui.info(self.no_exit);
                None
            }
        })
    }
}

/// The session's, but `submit` and `turn` resolve a slash command first
/// ([`SlashBackend::resolved`]), and an interrupt stops a slash command too.
#[warn(clippy::missing_trait_methods)]
#[async_trait]
impl Backend for SlashBackend {
    fn meta(&self) -> Meta {
        Backend::meta(&self.session)
    }

    async fn submit(&self, input: Input) -> Result<(), SessionError> {
        match self.resolved(input).await? {
            Some(input) => Backend::submit(&self.session, input).await,
            None => Ok(()),
        }
    }

    /// A slash command that sends nothing on ran no turn: it answers as a
    /// turn that ended.
    async fn turn(&self, input: Input) -> Result<TurnOutcome, SessionError> {
        match self.resolved(input).await? {
            Some(input) => Backend::turn(&self.session, input).await,
            None => Ok(TurnOutcome::new(StopReason::EndTurn)),
        }
    }

    async fn control(&self, control: Control) -> Result<(), SessionError> {
        if matches!(control, Control::Interrupt) {
            self.running.lock().unwrap().cancel();
        }
        Backend::control(&self.session, control).await
    }

    async fn answer(&self, ask: u64, answer: Answer) -> Result<(), SessionError> {
        Backend::answer(&self.session, ask, answer).await
    }

    fn subscribe(&self, after: u64) -> Subscription {
        Backend::subscribe(&self.session, after)
    }

    async fn snapshot(&self) -> Result<Snapshot, SessionError> {
        Backend::snapshot(&self.session).await
    }

    async fn history(&self) -> Result<History, SessionError> {
        Backend::history(&self.session).await
    }

    /// The session's, haest's own slash commands first.
    async fn inventory(&self) -> Result<Inventory, SessionError> {
        let mut offered = Backend::inventory(&self.session).await?;
        let own = BUILTIN.iter().map(|c| (*c).to_string());
        offered.commands.splice(0..0, own);
        Ok(offered)
    }

    async fn close(&self) {
        Backend::close(&self.session).await;
    }
}
