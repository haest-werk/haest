//! What one connection keeps: the host's conversations, what the client
//! takes, and the sessions it opened ([`Live`]), each with what its parts
//! share.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use agent_client_protocol::{
    Error,
    v1::schema::{ClientCapabilities, SessionId, ToolCallContent},
};
use haest_runtime::{HubUi, Runtime};
use haest_session::SessionHandle;
use tokio::{sync::watch, task::JoinHandle};

use crate::ConversationsRef;

/// A session's conversation, as the session driver runs it.
pub(crate) type Session = SessionHandle<Runtime<HubUi>>;

/// The optional updates the client said it takes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ClientCaps {
    /// `notice` updates (`session.notices`).
    pub(crate) notices: bool,
    /// Subagents as child sessions (`subagents`).
    pub(crate) subagents: bool,
}

impl ClientCaps {
    pub(crate) fn of(caps: &ClientCapabilities) -> Self {
        Self {
            notices: caps.session.as_ref().is_some_and(|s| s.notices.is_some()),
            subagents: caps.subagents.is_some(),
        }
    }
}

/// The connection's state, shared by every handler.
pub(crate) struct State {
    /// How a conversation is built.
    pub(crate) conversations: ConversationsRef,
    /// Where a request that names no directory looks.
    pub(crate) cwd: PathBuf,
    caps: Mutex<ClientCaps>,
    sessions: Mutex<HashMap<String, Arc<Live>>>,
    streams: AtomicU64,
}

impl State {
    pub(crate) fn new(conversations: ConversationsRef, cwd: PathBuf) -> Self {
        Self {
            conversations,
            cwd,
            caps: Mutex::default(),
            sessions: Mutex::default(),
            streams: AtomicU64::new(0),
        }
    }

    pub(crate) fn caps(&self) -> ClientCaps {
        *self.caps.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn set_caps(&self, caps: ClientCaps) {
        *self.caps.lock().unwrap_or_else(PoisonError::into_inner) = caps;
    }

    /// A new stream id for a session's hub: haest's frames name it, the
    /// client never sees it.
    pub(crate) fn stream_id(&self) -> String {
        format!("acp-{}", self.streams.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<Live>>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The open session `id`; [`no_session`] when there is none.
    pub(crate) fn session(&self, id: &SessionId) -> Result<Arc<Live>, Error> {
        self.sessions()
            .get(&*id.0)
            .cloned()
            .ok_or_else(|| no_session(id))
    }

    pub(crate) fn insert(&self, live: Arc<Live>) {
        self.sessions().insert(live.id.0.to_string(), live);
    }

    pub(crate) fn remove(&self, id: &SessionId) -> Option<Arc<Live>> {
        self.sessions().remove(&*id.0)
    }

    /// Close every session still open: their conversations end, their
    /// files are saved. The client has gone.
    pub(crate) async fn close_all(&self) {
        let open: Vec<Arc<Live>> = self.sessions().drain().map(|(_, l)| l).collect();
        for live in open {
            live.close().await;
        }
    }
}

/// The error for a request on a session not open on this connection.
pub(crate) fn no_session(id: &SessionId) -> Error {
    Error::invalid_params().data(format!("no open session {}", id.0))
}

/// An open session.
pub(crate) struct Live {
    /// Its id: the haest session file's.
    pub(crate) id: SessionId,
    /// Its conversation.
    pub(crate) session: Session,
    /// How far its stream has been told the client.
    pub(crate) relay: Relay,
    /// The task telling the client its stream.
    pub(crate) forward: JoinHandle<()>,
}

impl Live {
    /// End the conversation (what it started stopped, its file saved), then
    /// the task that told its stream.
    pub(crate) async fn close(&self) {
        self.session.close().await;
        self.forward.abort();
    }

    /// Wait until the client has been told every frame the stream holds now.
    pub(crate) async fn told(&self) {
        self.relay.reached(self.session.hub().last_seq()).await;
    }
}

/// How far a session's stream has been told the client: the seq of the last
/// frame the forwarder sent on.
#[derive(Debug, Clone)]
pub(crate) struct Relay(watch::Receiver<u64>);

impl Relay {
    /// The forwarder's end, and a relay that reads it.
    pub(crate) fn channel() -> (watch::Sender<u64>, Self) {
        let (tx, rx) = watch::channel(0);
        (tx, Self(rx))
    }

    /// Wait until frame `seq` has been told the client, or the forwarder
    /// has gone (the session ended).
    pub(crate) async fn reached(&self, seq: u64) {
        let mut rx = self.0.clone();
        let _gone = rx.wait_for(|told| *told >= seq).await;
    }
}

/// The tool calls the client has been told of that have not run yet, by
/// id, each with what it holds of it: an approval ask on one of them is
/// shown on it, in its session, and says its content again, since the
/// ask's content replaces the call's. A call's id is its provider's, which
/// is unique across a conversation's agents.
#[derive(Debug, Clone, Default)]
pub(crate) struct Announced(Arc<Mutex<HashMap<String, Held>>>);

/// What the client holds of a call that has not run.
#[derive(Debug)]
pub(crate) struct Held {
    /// The session it is on: the conversation's, or a subagent's child
    /// session for a client that takes subagents.
    pub(crate) session: SessionId,
    /// Its content as the forwarder told it (an edit's diff).
    pub(crate) content: Vec<ToolCallContent>,
    /// An ask on it replaced that content with the ask's own.
    pub(crate) asked: bool,
}

impl Held {
    /// The content an ask replaced with its own, to put back; None when no
    /// ask did.
    pub(crate) fn before_ask(self) -> Option<Vec<ToolCallContent>> {
        self.asked.then_some(self.content)
    }
}

impl Announced {
    fn calls(&self) -> MutexGuard<'_, HashMap<String, Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The client was told of call `id` on `session`, and that its content
    /// is `content` when there is one: an update's content replaces the
    /// call's.
    pub(crate) fn told(&self, session: &SessionId, id: &str, content: Option<&[ToolCallContent]>) {
        let mut calls = self.calls();
        let held = calls.entry(id.to_string()).or_insert_with(|| Held {
            session: session.clone(),
            content: Vec::new(),
            asked: false,
        });
        if let Some(content) = content {
            held.content = content.to_vec();
        }
    }

    /// An ask goes out on call `id`: the session the call is on, and the
    /// content the client holds of it, which the ask's own replaces; None
    /// when it was not told of the call, or the call has run.
    pub(crate) fn ask(&self, id: &str) -> Option<(SessionId, Vec<ToolCallContent>)> {
        let mut calls = self.calls();
        let held = calls.get_mut(id)?;
        held.asked = true;
        Some((held.session.clone(), held.content.clone()))
    }

    /// Call `id` has run: no ask comes on it any more, so what it held is
    /// let go, and handed back; None when the client was not told of it.
    pub(crate) fn ran(&self, id: &str) -> Option<Held> {
        self.calls().remove(id)
    }

    /// The turn of the agent whose calls are on `session` has ended: a call
    /// of it still held never gets a result (a failed answer's calls are
    /// dropped, a durable run renames its ids, a result was lost in a gap),
    /// so it is let go. Another agent's calls (a subagent's that runs on)
    /// stay.
    pub(crate) fn ended(&self, session: &SessionId) {
        self.calls().retain(|_, held| held.session != *session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turn's end lets go of what its agent's calls held, the ones that
    /// will never get a result too (a failed answer's, a durable run's
    /// renamed ids): an agent still running keeps its own.
    #[test]
    fn a_turns_end_lets_go_of_its_agents_calls() {
        let (main, sub) = (SessionId::from("s"), SessionId::from("s:sub"));
        let calls = Announced::default();
        calls.told(&main, "stripped", Some(&[]));
        calls.told(&sub, "running", Some(&[]));
        calls.ended(&main);
        assert!(calls.ask("stripped").is_none(), "it will never run");
        let (session, _) = calls.ask("running").expect("the subagent runs on");
        assert_eq!(session, sub);
    }

    /// An ask on a call marks it, and its result hands back what it held
    /// before the ask, once.
    #[test]
    fn a_call_that_ran_hands_back_what_it_held_once() {
        let main = SessionId::from("s");
        let calls = Announced::default();
        calls.told(&main, "c", Some(&[ToolCallContent::from("the diff")]));
        calls.told(&main, "c", None);
        let (_, held) = calls.ask("c").expect("told");
        assert_eq!(held, [ToolCallContent::from("the diff")]);
        let ran = calls.ran("c").expect("told");
        assert_eq!(ran.before_ask(), Some(held));
        assert!(calls.ran("c").is_none());
        calls.told(&main, "d", Some(&[]));
        let ran = calls.ran("d").expect("told");
        assert_eq!(ran.before_ask(), None, "no ask: nothing to put back");
    }
}
