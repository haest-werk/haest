//! A conversation served to a program instead of a terminal: the session
//! itself, but a person's line that starts with `/` is a slash command,
//! resolved as every haest host resolves one ([`Runtime::slash`]). A turn
//! from another agent never runs one: `/plan off` or `/budget 1000` from an
//! agent is text the model reads, as any other line an agent sends.

use std::sync::Mutex;

use async_trait::async_trait;
use haest_core::{
    StopReason, TurnOutcome,
    side_question::{SideAnswer, SideExchange},
};
use haest_session::{
    Backend, Control, History, Input, Meta, SessionError, SessionHandle, Subscription,
};
use haest_wire::{Answer, Commands, Inventory, Origin, Snapshot};
use tokio_util::sync::CancellationToken;

use crate::{
    Runtime, Slash, Ui,
    slash::{BTW_USAGE, no_side_answer, split_command},
};

/// The session, with a person's slash commands resolved on their way in.
pub struct SlashBackend<U: Ui + 'static> {
    session: SessionHandle<Runtime<U>>,
    /// Where a command that is stopped says so: the runtime is busy with
    /// the command then, so this is the conversation's UI, held apart.
    ui: U,
    /// What a line that would quit a terminal is told instead: no terminal
    /// is there to quit, and how this conversation ends differs by host.
    no_exit: &'static str,
    /// Stops the slash commands that run: each runs under a child of it
    /// ([`stop`](Self::stop)), and an interrupt cancels it and puts a fresh
    /// one in its place, so it gives up every command started before it (a
    /// mod's that never answers, a `/btw` whose model is slow, one queued
    /// behind another), as Ctrl+C does at haest's own prompt, and none
    /// started after it.
    running: Mutex<CancellationToken>,
}

impl<U: Ui + 'static> std::fmt::Debug for SlashBackend<U> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlashBackend")
            .field("no_exit", &self.no_exit)
            .finish_non_exhaustive()
    }
}

/// What [`SlashBackend::resolved`] decided for an input.
enum Resolved {
    /// Send this input to the conversation as a turn.
    Send(Input),
    /// A slash command handled it and finished normally.
    Done,
    /// An interrupt stopped the slash command before it finished.
    Stopped,
}

impl<U: Ui + 'static> SlashBackend<U> {
    /// `session`, its commands' words said on `ui` (the conversation's own),
    /// and `no_exit` told for `/exit`.
    pub fn new(session: SessionHandle<Runtime<U>>, ui: U, no_exit: &'static str) -> Self {
        Self {
            session,
            ui,
            no_exit,
            running: Mutex::new(CancellationToken::new()),
        }
    }

    /// `input` as the conversation takes it: a person's slash command runs
    /// first, and what it sends on (a skill's body, a mod's prompt, a line
    /// no command knows) is the input then. Anyone else's line is the input
    /// as it came.
    async fn resolved(&self, input: Input) -> Result<Resolved, SessionError> {
        let person = matches!(input.origin, Origin::Human);
        if !person || !input.text.trim_start().starts_with('/') {
            return Ok(Resolved::Send(input));
        }
        let stop = self.stop();
        if let Some(("btw", question)) = split_command(&input.text) {
            return Ok(if self.btw(question, &stop).await {
                Resolved::Stopped
            } else {
                Resolved::Done
            });
        }
        let Input { text, origin, .. } = input;
        let heed = stop.clone();
        let command = self
            .session
            .with(move |rt| Box::pin(async move { rt.slash(&text, &heed).await }));
        let outcome = tokio::select! {
            biased;
            () = stop.cancelled() => {
                self.ui.warn(STOPPED);
                return Ok(Resolved::Stopped);
            }
            outcome = command => outcome?,
        };
        if stop.is_cancelled() {
            self.ui.warn(STOPPED);
            return Ok(Resolved::Stopped);
        }
        Ok(match outcome {
            Slash::Send(text) => Resolved::Send(Input::new(text, origin)),
            Slash::Exit => {
                self.ui.info(self.no_exit);
                Resolved::Done
            }
            // Done, or an outcome newer than this crate: the command had its say.
            _ => Resolved::Done,
        })
    }

    /// A person's `/btw`, answered beside the session at once, a running
    /// turn's included, and said on the UI: not a command the runtime runs
    /// between turns, which would wait for the turn to end. `stop` (an
    /// interrupt) gives it up, its model call with it; returns `true` when
    /// stopped.
    async fn btw(&self, question: &str, stop: &CancellationToken) -> bool {
        if question.is_empty() {
            self.ui.error(BTW_USAGE);
            return false;
        }
        let answered = tokio::select! {
            biased;
            () = stop.cancelled() => {
                self.ui.warn(STOPPED);
                return true;
            }
            answered = self.session.side_question(question, &[]) => answered,
        };
        if stop.is_cancelled() {
            self.ui.warn(STOPPED);
            return true;
        }
        match answered {
            Ok(answer) => self.ui.info(&answer.response),
            Err(SessionError::SideQuestion(why)) => self.ui.error(&no_side_answer(&why)),
            Err(e) => self.ui.error(&no_side_answer(&e)),
        }
        false
    }

    /// What stops a slash command starting now: the next interrupt.
    fn stop(&self) -> CancellationToken {
        self.running.lock().unwrap().child_token()
    }
}

/// What a person reads when an interrupt gave up their slash command.
const STOPPED: &str = "Stopped the command.";

/// The session's, but `submit` and `turn` resolve a person's slash command
/// first, as [`Runtime::slash`] does, and an interrupt stops a slash command
/// too.
#[warn(clippy::missing_trait_methods)]
#[async_trait]
impl<U: Ui + 'static> Backend for SlashBackend<U> {
    fn meta(&self) -> Meta {
        Backend::meta(&self.session)
    }

    async fn submit(&self, input: Input) -> Result<(), SessionError> {
        match self.resolved(input).await? {
            Resolved::Send(input) => Backend::submit(&self.session, input).await,
            Resolved::Done | Resolved::Stopped => Ok(()),
        }
    }

    /// A slash command that sends nothing on ran no turn: it answers as a
    /// turn that ended, or aborted when an interrupt stopped it.
    async fn turn(&self, input: Input) -> Result<TurnOutcome, SessionError> {
        match self.resolved(input).await? {
            Resolved::Send(input) => Backend::turn(&self.session, input).await,
            Resolved::Done => Ok(TurnOutcome::new(StopReason::EndTurn)),
            Resolved::Stopped => Ok(TurnOutcome::new(StopReason::Aborted)),
        }
    }

    async fn control(&self, control: Control) -> Result<(), SessionError> {
        if matches!(control, Control::Interrupt) {
            let fresh = CancellationToken::new();
            let stopped = std::mem::replace(&mut *self.running.lock().unwrap(), fresh);
            stopped.cancel();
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

    async fn inventory(&self) -> Result<Inventory, SessionError> {
        Backend::inventory(&self.session).await
    }

    async fn commands(&self) -> Result<Commands, SessionError> {
        Backend::commands(&self.session).await
    }

    async fn side_question(
        &self,
        question: &str,
        earlier: &[SideExchange],
    ) -> Result<SideAnswer, SessionError> {
        Backend::side_question(&self.session, question, earlier).await
    }

    async fn close(&self) {
        Backend::close(&self.session).await;
    }
}
