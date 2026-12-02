//! [`AgentView`]: an agent's conversation as another task reads it, a turn
//! running or not.

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
};

use crate::{agent::Agent, deps::AgentDeps, messages::Message, provider::Effort};

/// What an agent last published of itself for its views.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    pub(crate) history: Arc<Vec<Message>>,
    pub(crate) model_spec: String,
    pub(crate) effort: Option<Effort>,
    pub(crate) routing_key: Option<String>,
}

/// Where an agent publishes and its views read: one per agent, shared by
/// every view of it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Published(Arc<Mutex<Seen>>);

/// Only this file's code runs under the lock, so a poisoned one is a bug here.
impl Published {
    fn lock(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().expect("the agent view's lock poisoned")
    }

    /// Whether any view reads it: the agent alone holds it otherwise.
    fn watched(&self) -> bool {
        Arc::strong_count(&self.0) > 1
    }
}

/// An agent's conversation as another task reads it, a turn running or not:
/// its history, its model spec and its effort, as the agent last published
/// them. [`Agent::view`] makes one; a cheap `Clone`, every clone reading the
/// same agent.
///
/// A running turn publishes before each model call and once each answer
/// lands, so a view reads the turn as of its last model call or answer:
/// never a message half written, and an answer whose tool calls still run
/// is there, its calls with no result yet. The turn's end publishes, and so
/// does every change between turns ([`Agent::replace_history`], a
/// compaction, [`Agent::set_model_spec`], [`Agent::set_effort`],
/// [`Agent::set_routing_key`]). A turn dropped part way leaves what it last
/// published until the next turn starts.
///
/// An agent no view reads publishes nothing: publishing copies the history.
///
/// What a view is for: [`side_question`](Self::side_question).
///
/// ```
/// # #[cfg(feature = "testing")]
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// use haest_core::{
///     Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, ShutWorkspace, Tools,
///     testing::{ScriptedProvider, text_answer},
/// };
///
/// let provider = ScriptedProvider::new([text_answer("hello")]);
/// let shared = SharedDeps::new(provider.resolver(), "/", ShutWorkspace);
/// let mut agent = Agent::new(AgentDeps::new(shared, Tools::new(), ""), AgentOptions::new("scripted:m"));
/// let view = agent.view();
///
/// agent.run("say hello", &mut Vec::<LoopEvent>::new()).await;
/// assert_eq!(view.history().len(), 2, "the turn's input and its answer");
/// assert_eq!(view.model_spec(), "scripted:m");
/// # }
/// # #[cfg(not(feature = "testing"))]
/// # fn main() {}
/// ```
#[derive(Clone)]
pub struct AgentView {
    deps: AgentDeps,
    published: Published,
}

/// The model spec and how long the history is; not the history itself.
impl fmt::Debug for AgentView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seen = self.published.lock();
        f.debug_struct("AgentView")
            .field("model_spec", &seen.model_spec)
            .field("history_len", &seen.history.len())
            .finish_non_exhaustive()
    }
}

impl AgentView {
    /// The history as the agent last published it, oldest first.
    pub fn history(&self) -> Vec<Message> {
        self.published.lock().history.to_vec()
    }

    /// The model spec (`provider:model`) as the agent last published it.
    pub fn model_spec(&self) -> String {
        self.published.lock().model_spec.clone()
    }

    /// What the agent last published, as one consistent copy.
    pub(crate) fn seen(&self) -> Seen {
        self.published.lock().clone()
    }

    /// The agent's deps: fixed for its life.
    pub(crate) fn deps(&self) -> &AgentDeps {
        &self.deps
    }
}

impl Agent {
    /// A view of this conversation another task reads while a turn runs
    /// ([`AgentView`]), current as of now.
    pub fn view(&self) -> AgentView {
        self.publish_now();
        AgentView {
            deps: self.deps.clone(),
            published: self.published.clone(),
        }
    }

    /// What a view reads, published now if any view reads it.
    pub(crate) fn publish(&self) {
        if self.published.watched() {
            self.publish_now();
        }
    }

    fn publish_now(&self) {
        // Copied before the lock: a view's read never waits on the copy.
        let seen = Seen {
            history: Arc::new(self.history.clone()),
            model_spec: self.model_spec.clone(),
            effort: self.effort,
            routing_key: self.cache.routing_key.clone(),
        };
        *self.published.lock() = seen;
    }
}
