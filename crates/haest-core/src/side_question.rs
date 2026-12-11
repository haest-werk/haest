//! A side question: the conversation's model asked something beside the
//! conversation, with the conversation as its context
//! ([`AgentView::side_question`]). One model call that runs no tool and
//! reads the conversation's prompt cache, nothing of it kept in the
//! conversation's history, and its cost on the conversation's ledger.

use tokio_util::sync::CancellationToken;

use crate::{
    agent::{AgentView, open_calls_answered},
    deps::NoHooks,
    ledger::Ledger,
    messages::{AssistantMessage, AssistantPart, Message, Usage},
    provider::{ModelError, ResolvedModel},
    text_reply::{NoText, ToolCalls, ask_text},
};

/// What the model reads before each side question.
const SIDE_QUESTION: &str = "A side question about the conversation above, asked beside it: answer it in this one reply, from what the conversation already holds. No tool runs for this reply, even one offered above, and nothing here reaches the conversation: do not call a tool, do not offer to look something up, and do not promise to do anything later. If the conversation does not hold the answer, say so. The question:";

/// `question` as the model reads it.
fn asked(question: &str) -> Message {
    Message::user(format!("{SIDE_QUESTION}\n\n{question}"))
}

/// An earlier answer of the side thread, as the model `resolved` gave it.
fn answered(resolved: &ResolvedModel, response: &str) -> Message {
    let mut answer = AssistantMessage::start(resolved.provider().id(), resolved.model());
    answer.content.push(AssistantPart::Text {
        text: response.to_string(),
    });
    Message::Assistant(answer)
}

/// One earlier question of a side thread and its answer:
/// [`AgentView::side_question`] reads them, oldest first, before the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SideExchange {
    /// What was asked.
    pub question: String,
    /// What the model answered.
    pub response: String,
}

impl SideExchange {
    /// `question`, answered with `response`.
    pub fn new(question: impl Into<String>, response: impl Into<String>) -> Self {
        Self {
            question: question.into(),
            response: response.into(),
        }
    }
}

/// A side question's answer ([`AgentView::side_question`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct SideAnswer {
    /// The model's answer.
    pub response: String,
    /// The model it asked, `provider:model`: the conversation's at the time.
    pub model_spec: String,
    /// What the call cost: already on the conversation's ledger, toward no
    /// turn's caps. A host that logs spend per request logs it from here.
    pub usage: Usage,
}

/// Why a side question has no answer. Each variant that made a call carries
/// what it cost, already on the conversation's ledger.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SideQuestionError {
    /// The question is empty, or only white space: no call was made.
    #[error("the side question is empty")]
    NoQuestion,
    /// The conversation has spent its budget
    /// ([`Ledger::exhausted`](crate::ledger::Ledger::exhausted)): no call
    /// was made, as no turn's is.
    #[error("{message}")]
    OverBudget {
        /// The ledger's words: what was spent, the cap, and the host's way
        /// to raise it.
        message: String,
    },
    /// The conversation's model spec resolves to no provider: no call was
    /// made.
    #[error(transparent)]
    Model(#[from] ModelError),
    /// The call failed: the provider's words.
    #[error("the model call failed: {message}")]
    Failed {
        /// What the provider said.
        message: String,
        /// What the call cost.
        usage: Usage,
    },
    /// The model answered, but with no whole text: it said nothing, its
    /// reply was cut off or refused, or it called a tool and said nothing
    /// beside it (the call is never run).
    #[error("the model gave no answer: {why}")]
    NoAnswer {
        /// Why the reply is no answer.
        why: String,
        /// What the call cost.
        usage: Usage,
    },
    /// Cancelled before the answer came.
    #[error("the side question was cancelled")]
    Cancelled {
        /// What the call cost, as far as it came.
        usage: Usage,
    },
}

impl SideQuestionError {
    /// What the call cost before it failed; nothing when none was made.
    pub fn usage(&self) -> Usage {
        match self {
            Self::NoQuestion | Self::OverBudget { .. } | Self::Model(_) => Usage::default(),
            Self::Failed { usage, .. }
            | Self::NoAnswer { usage, .. }
            | Self::Cancelled { usage } => usage.clone(),
        }
    }
}

impl AgentView {
    /// Ask the conversation's model `question` beside the conversation: one
    /// model call whose context is the conversation as this view reads it
    /// now (a turn running or not), then `earlier`'s exchanges, oldest
    /// first, then the question. The answer is the model's whole text.
    ///
    /// The call is the request the conversation's next turn would send,
    /// built by the loop's own builder from what the view read: the system
    /// prompt built now, the tools on offer (the tool baseline, for a model
    /// that takes tool changes), the provider-side web search, the model,
    /// effort and routing key, the history, and the cache breakpoints the
    /// conversation's policy places. Only its last messages are its own: the
    /// side thread and the question, after the prefix the provider cached.
    /// A provider caches the tools, then the system prompt, then the
    /// messages, so a request without the tools, or with another system
    /// prompt, would read none of that cache (and Anthropic refuses a
    /// thinking block replayed under other tools). A tool call of the last
    /// answer still running reads as still open.
    ///
    /// The model sees the tools but runs none: the question tells it so,
    /// and a call it makes anyway is never run. Text it gave beside the call
    /// is the answer; a call with no text is
    /// [`SideQuestionError::NoAnswer`].
    ///
    /// Nothing reaches the conversation's history: no message is added, and
    /// its hooks hear nothing (media the model cannot take is withheld
    /// silently, a cache plan the model's cache cannot take is fixed
    /// silently), except that a call the provider sent again at a lower
    /// output cap is a warning, as a turn's is. What the call cost,
    /// answered or not, goes on the conversation's ledger
    /// ([`SharedDeps::ledger`](crate::SharedDeps::ledger)), as every model
    /// call of the conversation does, so its caps count it;
    /// [`SideAnswer::usage`] and [`SideQuestionError::usage`] say what it
    /// was. It counts toward no turn's caps: it is not the turn's work. A
    /// conversation whose ledger is spent asks no side question, as it
    /// starts no model call of a turn.
    ///
    /// # Errors
    ///
    /// [`SideQuestionError::NoQuestion`] when `question` is empty or only
    /// white space, [`SideQuestionError::OverBudget`] when the ledger is
    /// spent, and [`SideQuestionError::Model`] when the model spec resolves
    /// to no provider (no call made by any of them);
    /// [`SideQuestionError::Failed`] with the
    /// provider's words; [`SideQuestionError::NoAnswer`] when the reply is
    /// no whole text (a tool call with no text beside it among them);
    /// [`SideQuestionError::Cancelled`] when `cancel` fired.
    ///
    /// # Examples
    ///
    /// ```
    /// # #[cfg(feature = "testing")]
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::side_question::SideQuestionError> {
    /// use haest_core::{
    ///     Agent, AgentDeps, AgentOptions, Message, SharedDeps, ShutWorkspace, Tools,
    ///     side_question::SideExchange,
    ///     testing::{ScriptedProvider, text_answer},
    /// };
    /// use tokio_util::sync::CancellationToken;
    ///
    /// let provider = ScriptedProvider::new([text_answer("The shed.")]);
    /// let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace);
    /// let opts = AgentOptions::new("scripted:m").with_history(vec![Message::user("paint the shed")]);
    /// let agent = Agent::new(AgentDeps::new(shared, Tools::new(), ""), opts);
    ///
    /// let earlier = [SideExchange::new("which colour?", "Blue.")];
    /// let answer = agent.view().side_question("what are we painting?", &earlier, &CancellationToken::new()).await?;
    /// assert_eq!(answer.response, "The shed.");
    /// assert_eq!(agent.history().len(), 1, "the conversation keeps none of it");
    /// // The conversation first, the side thread and the question after it.
    /// assert_eq!(provider.requests()[0].messages.len(), 4);
    /// # Ok(())
    /// # }
    /// # #[cfg(not(feature = "testing"))]
    /// # fn main() {}
    /// ```
    pub async fn side_question(
        &self,
        question: &str,
        earlier: &[SideExchange],
        cancel: &CancellationToken,
    ) -> Result<SideAnswer, SideQuestionError> {
        if question.trim().is_empty() {
            return Err(SideQuestionError::NoQuestion);
        }
        let ledger = self.deps().shared().ledger();
        if let Some(message) = ledger.and_then(Ledger::exhausted) {
            return Err(SideQuestionError::OverBudget { message });
        }
        let seen = self.seen();
        // Quiet: the conversation's hooks hear nothing of it (an effort
        // fitted, media withheld).
        let deps = self.deps().clone().with_hooks(NoHooks);
        let basis = seen.basis(&deps);
        let resolved = deps.shared().models().resolve(&seen.model_spec)?;
        let mut messages = open_calls_answered(seen.history.to_vec());
        for exchange in earlier {
            messages.push(asked(&exchange.question));
            messages.push(answered(&resolved, &exchange.response));
        }
        messages.push(asked(question));
        let built = basis.request(&resolved, &messages, cancel.clone());
        let mut req = built.await.req;
        // What the check fixes, the turn's own calls tell.
        basis.plan(&mut req);
        // The conversation's own hooks: a clamped call is said, as a turn's is.
        let hooks = self.deps().shared().hooks();
        let reply = ask_text(&resolved, req, ToolCalls::KeepText, hooks.as_ref()).await;
        let usage = reply.usage;
        // The ledger every model call of the conversation is charged to,
        // the turn's own calls' included: so its caps count this one too.
        if let Some(ledger) = ledger {
            ledger.charge(&usage);
        }
        match reply.text {
            Ok(response) => Ok(SideAnswer {
                response,
                model_spec: seen.model_spec,
                usage,
            }),
            Err(NoText::Failed(message)) => Err(SideQuestionError::Failed { message, usage }),
            Err(NoText::Cancelled) => Err(SideQuestionError::Cancelled { usage }),
            Err(why) => Err(SideQuestionError::NoAnswer {
                why: why.to_string(),
                usage,
            }),
        }
    }
}

#[cfg(test)]
mod tests;
