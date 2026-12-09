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
use haest_mods::ApprovalRequest;
use haest_runtime::{HubUi, Runtime, SlashBackend};
use haest_session::{Backend, Control, SessionHandle};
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
    /// The conversation behind [`SlashBackend`], so a person's slash commands
    /// and turns share one interrupt path.
    pub(crate) backend: SlashBackend<HubUi>,
    /// How far its stream has been told the client.
    pub(crate) relay: Relay,
    /// The task telling the client its stream.
    pub(crate) forward: JoinHandle<()>,
    /// How many `session/cancel`s it got, so a prompt the session gives
    /// back unread knows whether the client cancelled it ([`Self::cancel`]).
    pub(crate) cancelled: AtomicU64,
}

impl Live {
    /// The client's `session/cancel`: counted, then the conversation's stop.
    pub(crate) async fn cancel(&self) {
        self.cancelled.fetch_add(1, Ordering::SeqCst);
        let _ = self.backend.control(Control::Interrupt).await;
    }

    /// How many `session/cancel`s it got so far.
    pub(crate) fn cancels(&self) -> u64 {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// End the conversation (what it started stopped, its file saved), then
    /// the task that told its stream.
    pub(crate) async fn close(&self) {
        self.backend.close().await;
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

/// The child session the subagent `agent` of the conversation on `main` is
/// told on, for a client that takes subagents.
pub(crate) fn subagent_session(main: &SessionId, agent: &str) -> SessionId {
    SessionId::from(format!("{}:{agent}", main.0))
}

/// The tool calls the client has been told of that have not run yet, by
/// the session each is on and its id, with what the client holds of it:
/// an approval ask on one of them is shown on it, in its session, and says
/// its content again, since the ask's content replaces the call's. A
/// call's id is unique among one agent's calls only (haest-core renames a
/// repeated one): a provider that numbers its calls per answer gives a
/// subagent's calls the ids of its parent's, and the session tells the
/// two apart.
#[derive(Debug, Clone, Default)]
pub(crate) struct Announced(Arc<Mutex<HashMap<(SessionId, String), Held>>>);

/// What the client holds of a call that has not run.
#[derive(Debug, Default)]
pub(crate) struct Held {
    /// Its tool, as the model called it.
    tool: String,
    /// Its title as the forwarder told it (a command, as the model wrote
    /// it).
    title: String,
    /// Its content as the forwarder told it (an edit's diff).
    content: Vec<ToolCallContent>,
    /// An ask on it replaced that content with the ask's own.
    asked: bool,
}

/// The call an ask goes on, as the client holds it.
#[derive(Debug, PartialEq)]
pub(crate) struct OnCall {
    /// The session it is on.
    pub(crate) session: SessionId,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) content: Vec<ToolCallContent>,
}

impl Held {
    /// The content an ask replaced with its own, to put back; None when no
    /// ask did.
    pub(crate) fn before_ask(self) -> Option<Vec<ToolCallContent>> {
        self.asked.then_some(self.content)
    }
}

impl Announced {
    fn calls(&self) -> MutexGuard<'_, HashMap<(SessionId, String), Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The client was told of call `id` on `session`: that it is of
    /// `tool`, titled `title`, holding `content`, each when the update says
    /// it (a tool's name is not empty), as an update's replaces the call's.
    /// A stream may start a call before it has its tool's name.
    pub(crate) fn told(
        &self,
        session: &SessionId,
        id: &str,
        tool: &str,
        title: Option<&str>,
        content: Option<&[ToolCallContent]>,
    ) {
        let mut calls = self.calls();
        let held = calls.entry((session.clone(), id.to_string())).or_default();
        if !tool.is_empty() {
            tool.clone_into(&mut held.tool);
        }
        if let Some(title) = title {
            title.clone_into(&mut held.title);
        }
        if let Some(content) = content {
            held.content = content.to_vec();
        }
    }

    /// An ask goes out on the call `req` holds up, of the conversation on
    /// `main`: the session that call is on (its subagent's,
    /// `req.subagent`), and its title and content as the client holds
    /// them; the ask's content replaces the call's. None when the client
    /// was not told of that call, or it has run: the ask goes on a call made
    /// for it.
    ///
    /// GUARD, past the fix that the ask names its subagent: None too when
    /// the call is held under another tool than the ask's (the ask is not
    /// about it), or when the ask names no subagent and a call of its tool
    /// with that id is held on another session as well (it may be
    /// either's). A made call shows the ask's own preview, never another
    /// call's.
    pub(crate) fn ask(&self, main: &SessionId, req: &ApprovalRequest) -> Option<OnCall> {
        let id = req.tool_use_id.as_ref()?;
        let session = match &req.subagent {
            Some(agent) => subagent_session(main, agent),
            None => main.clone(),
        };
        let mut calls = self.calls();
        let ambiguous = req.subagent.is_none()
            && calls.iter().any(|((on, other), held)| {
                other == id && *on != session && held.tool == req.tool_name
            });
        let key = (session, id.clone());
        let held = calls
            .get_mut(&key)
            .filter(|h| !ambiguous && h.tool == req.tool_name)?;
        held.asked = true;
        let (session, id) = key;
        let (title, content) = (held.title.clone(), held.content.clone());
        Some(OnCall {
            session,
            id,
            title,
            content,
        })
    }

    /// Call `id` on `session` has run: no ask comes on it any more, so what
    /// it held is let go, and handed back; None when the client was not
    /// told of it.
    pub(crate) fn ran(&self, session: &SessionId, id: &str) -> Option<Held> {
        self.calls().remove(&(session.clone(), id.to_string()))
    }

    /// The turn of the agent whose calls are on `session` has ended, not to
    /// wait: a call of it still held never gets a result (a failed answer's
    /// calls are dropped, a result was lost in a gap), so it is let go, and
    /// its id handed back for the client to be told it ended. Another
    /// agent's calls (a subagent's that runs on) stay. A turn that waits is
    /// not ended: the call it waits on gets its result when it goes on.
    pub(crate) fn ended(&self, session: &SessionId) -> Vec<String> {
        let mut calls = self.calls();
        let ended = calls.extract_if(|(on, _), _| on == session);
        ended.map(|((_, id), _)| id).collect()
    }
}

#[cfg(test)]
mod tests;
