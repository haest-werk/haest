//! The tokio side: finding the haests with a control socket, following an
//! attached one's stream, asking it things. Exactly what `haest ctl` does,
//! with haest's own client (`running_sessions`, `connect_session`).
//!
//! It runs on its own thread with its own tokio runtime and speaks to the UI
//! through two channels: [`Cmd`]s in, [`Event`]s out.
//!
//! Each attached haest gets one following connection (`events {after,
//! follow}`), and one more for what the window asks of it (a turn, a
//! control verb, an approval answer: [`Cmd::Send`]), each request written
//! in the order asked without waiting for the reply before it (`commands`):
//! a turn's reply comes only when the turn ends, and an interrupt must not
//! wait behind it, nor pass it (the haest serves a connection's requests
//! in the order they come, each taken before the next is read). A
//! `history` after a gap asks on a connection of its own.

mod commands;

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use haest::core::{error::report, messages::Message};
use haest::session::{Body, Frame};
use haest::transport::{TransportError, connect_session, running_sessions};
use haest::wire::{Access, Answer, Outbound, Request};
use serde_json::Value;
use thiserror::Error;
use tokio::{sync::mpsc, task::JoinHandle};

use self::commands::{Asks, commands};
use crate::model::AskId;

/// How often the control dir is looked at again.
const DISCOVER_EVERY: Duration = Duration::from_millis(1500);
/// How long a request that is not a turn may take, and how long any
/// request waits for its haest's connection to open. Shorter under test,
/// where a haest that never answers is the point. Not paused time
/// (`start_paused`): these tests talk to real Unix sockets, and paused time
/// jumps to the next timer whenever the runtime waits on that IO, so a
/// fake haest's `hello` would lose to the deadline it is tested against.
const ANSWER_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(10)
};

/// A haest found in the control dir, as its discovery file and `hello` say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The stream id: the socket's name, what a request names.
    pub sid: String,
    /// The conversation's session id.
    pub session: String,
    /// The model it runs, as `provider:model`.
    pub model: String,
    /// The haest's process id.
    pub pid: u32,
    /// What its socket lets a peer do: watch, or command too.
    pub access: Access,
    /// When it started, ms since the epoch (0 when only `hello` said it).
    pub started_ms: u64,
}

/// What a request was, so its reply lands in the right place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    /// Input: a turn, or a part of the running one. Its text, for the
    /// composer to get back when the person's stop leaves it unread.
    Turn {
        /// Its place in the order this window sent turns: what given-back
        /// texts are put back in.
        sent: u64,
        /// The text sent.
        text: String,
    },
    /// Stop the running turn.
    Interrupt,
    /// Switch to this model.
    SetModel(String),
    /// Change the effort; `None` is the model's own default.
    SetEffort(Option<String>),
    /// Answer this approval ask so.
    Answer(AskId, Answer),
}

/// Why a request to a haest got no reply. Show it with
/// [`report`]: a cause is its source.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LinkError {
    /// The haest said no, in its own words.
    #[error("{why}")]
    Refused {
        /// What the haest said.
        why: String,
    },
    /// The haest gave the turn back unread: the person stopped before a
    /// turn read it, so its text goes back into the composer.
    #[error("not read: {why}")]
    Unread {
        /// What the haest said.
        why: String,
    },
    /// The request never reached the haest, so nothing of it ran: a turn's
    /// text goes back into the composer.
    #[error("not sent")]
    NotSent {
        /// Why.
        #[source]
        source: Unsent,
    },
    /// The socket could not be reached, or failed mid-request.
    #[error("the haest's socket failed")]
    Transport {
        /// What failed.
        #[source]
        source: TransportError,
    },
    /// A request that is not a turn got no answer in time.
    #[error("no answer in {secs} s")]
    NoAnswer {
        /// How long it waited.
        secs: u64,
    },
    /// `history`'s answer has no `seq`.
    #[error("history has no seq")]
    HistoryWithoutSeq,
    /// `history`'s messages are not a list.
    #[error("history's messages do not read")]
    HistoryMessages {
        /// Why they do not read.
        #[source]
        source: serde_json::Error,
    },
}

/// Why a request never reached its haest ([`LinkError::NotSent`]).
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Unsent {
    /// The connection it opened failed: the socket is gone or refused it.
    #[error("the haest's socket did not open")]
    Connect {
        /// What failed.
        #[source]
        source: TransportError,
    },
    /// The connection it opened took no `hello` in time.
    #[error("no hello in {secs} s")]
    NoHello {
        /// How long it waited.
        secs: u64,
    },
    /// Asked while a connection failed to open: it waited behind the
    /// request that opened it, which says why.
    #[error("asked while the connection failed to open")]
    Behind,
    /// Its write failed: the haest's end had closed (it exited).
    #[error("its write failed")]
    Write {
        /// What failed.
        #[source]
        source: TransportError,
    },
}

impl From<TransportError> for LinkError {
    fn from(e: TransportError) -> Self {
        match e {
            TransportError::Refused(why) => Self::Refused { why },
            TransportError::Unread(why) => Self::Unread { why },
            source => Self::Transport { source },
        }
    }
}

/// What the link tells the UI.
#[derive(Debug)]
pub enum Event {
    /// The haests the control dir holds now, oldest first.
    Sessions(Vec<Found>),
    /// The following connection said hello.
    Attached {
        /// Which haest.
        sid: String,
        /// What its `hello` says about it.
        found: Found,
    },
    /// One frame of its stream.
    Frame {
        /// Which haest.
        sid: String,
        /// The frame.
        frame: Box<Frame>,
    },
    /// `history`'s answer after a gap: messages current to `seq`.
    History {
        /// Which haest.
        sid: String,
        /// The last frame the messages include.
        seq: u64,
        /// The conversation's messages.
        messages: Vec<Message>,
    },
    /// The following connection ended, and why.
    Lost {
        /// Which haest.
        sid: String,
        /// Why, in words for the window.
        why: String,
    },
    /// Something went wrong that the stream itself does not say.
    Note {
        /// Which haest.
        sid: String,
        /// What went wrong, in words for the window.
        text: String,
    },
    /// A request's reply.
    Reply {
        /// Which haest.
        sid: String,
        /// What the request was.
        tag: Tag,
        /// Its reply's value, or why there is none.
        result: Result<Option<Value>, LinkError>,
    },
}

/// What the UI asks the link.
#[derive(Debug)]
pub enum Cmd {
    /// Follow `sid`'s stream from after `after`.
    Attach {
        /// Which haest.
        sid: String,
        /// The last frame already seen (0: from the start).
        after: u64,
    },
    /// Stop following it.
    Detach {
        /// Which haest.
        sid: String,
    },
    /// Send it `request`.
    Send {
        /// Which haest.
        sid: String,
        /// The request.
        request: Request,
        /// What it is, so its reply lands in the right place.
        tag: Tag,
    },
}

/// The UI's handle on the link.
#[derive(Debug, Clone)]
pub struct Link {
    tx: mpsc::UnboundedSender<Cmd>,
}

/// The UI's end of the event channel.
pub type Events = async_channel::Receiver<Event>;

impl Link {
    /// The link on `runtime`, watching `dir` (relative to the working
    /// directory, or not).
    pub fn start(runtime: &tokio::runtime::Handle, dir: PathBuf) -> (Self, Events) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (events_tx, events) = async_channel::unbounded();
        runtime.spawn(run(Arc::new(dir), rx, events_tx));
        (Self { tx }, events)
    }

    /// A link whose commands go nowhere: replay and snapshots.
    pub fn detached() -> Self {
        let (tx, _rx) = mpsc::unbounded_channel();
        Self { tx }
    }

    /// Hand `cmd` to the link (a link that stopped drops it).
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

async fn run(
    dir: Arc<PathBuf>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    events: async_channel::Sender<Event>,
) {
    let discovering = tokio::spawn(discover(dir.clone(), events.clone()));
    let mut follows: HashMap<String, JoinHandle<()>> = HashMap::new();
    // One per haest the window asked something of, until it detaches: the
    // store sends only for a haest it shows and drops one only by
    // detaching, so an entry lives as long as the window shows its haest.
    // A haest that ended leaves an idle task here, its connection closed.
    let mut asking: HashMap<String, (Asks, JoinHandle<()>)> = HashMap::new();
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            Cmd::Attach { sid, after } => {
                if let Some(old) = follows.remove(&sid) {
                    old.abort();
                }
                let task = tokio::spawn(follow(dir.clone(), sid.clone(), after, events.clone()));
                follows.insert(sid, task);
            }
            Cmd::Detach { sid } => {
                if let Some(task) = follows.remove(&sid) {
                    task.abort();
                }
                // Its requests' connection closes with its task: what it
                // still waits for has nowhere to land once the window let go.
                if let Some((_, task)) = asking.remove(&sid) {
                    task.abort();
                }
            }
            Cmd::Send { sid, request, tag } => {
                let (asks, _) = asking.entry(sid.clone()).or_insert_with(|| {
                    let (asks, asked) = mpsc::unbounded_channel();
                    let task = commands(dir.clone(), sid.clone(), asked, events.clone());
                    (asks, tokio::spawn(task))
                });
                // Its task always runs while the link does: it ends only
                // once this sender is gone.
                let _ = asks.send((request, tag));
            }
        }
    }
    discovering.abort();
    follows.values().for_each(JoinHandle::abort);
    asking.values().for_each(|(_, task)| task.abort());
}

/// The control dir, looked at again and again; a change is an event.
async fn discover(dir: Arc<PathBuf>, events: async_channel::Sender<Event>) {
    let mut last: Option<Vec<Found>> = None;
    loop {
        let found: Vec<Found> = running_sessions(&dir)
            .await
            .iter()
            .map(|r| Found {
                sid: r.discovery.sid.clone(),
                session: r.session().to_string(),
                model: r.model_spec().to_string(),
                pid: r.discovery.pid,
                access: r.discovery.access,
                started_ms: r.discovery.started_ms,
            })
            .collect();
        if last.as_ref() != Some(&found) {
            last = Some(found.clone());
            if events.send(Event::Sessions(found)).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(DISCOVER_EVERY).await;
    }
}

/// `sid`'s stream after `after`, followed until it ends. A `gap` is
/// followed by a `history` on a second connection; the frames that arrive
/// meanwhile wait in the socket, so they come after it.
async fn follow(dir: Arc<PathBuf>, sid: String, after: u64, events: async_channel::Sender<Event>) {
    let lost = |why: String| Event::Lost {
        sid: sid.clone(),
        why,
    };
    let mut peer = match connect_session(&dir, &sid).await {
        Ok(peer) => peer,
        Err(e) => {
            let _ = events.send(lost(why_not(&e))).await;
            return;
        }
    };
    if let Some(found) = from_hello(&sid, peer.hello()) {
        let attached = Event::Attached {
            sid: sid.clone(),
            found,
        };
        if events.send(attached).await.is_err() {
            return;
        }
    }
    let asked = Request::Events {
        after,
        follow: true,
    };
    let events_id = match peer.send(asked).await {
        Ok(id) => id,
        Err(e) => {
            let _ = events.send(lost(why_not(&e))).await;
            return;
        }
    };
    loop {
        let frame = match peer.recv().await {
            None => {
                let _ = events
                    .send(lost("the haest closed its socket".into()))
                    .await;
                return;
            }
            Some(Err(TransportError::NotAFrame(_))) => continue,
            Some(Err(e)) => {
                let _ = events.send(lost(why_not(&e))).await;
                return;
            }
            Some(Ok(frame)) => frame,
        };
        match &frame.body {
            Body::Wire(Outbound::Hello(_)) => continue,
            Body::Wire(Outbound::Reply(reply)) => {
                if reply.id == events_id && !reply.ok {
                    let why = reply.error.clone().unwrap_or_else(|| "refused".into());
                    let _ = events
                        .send(lost(format!("the stream was refused: {why}")))
                        .await;
                    return;
                }
                continue;
            }
            Body::Wire(Outbound::Gap { .. }) => {
                let gap = Event::Frame {
                    sid: sid.clone(),
                    frame: Box::new(frame),
                };
                if events.send(gap).await.is_err() {
                    return;
                }
                let caught_up = match history(&dir, &sid).await {
                    Ok((seq, messages)) => Event::History {
                        sid: sid.clone(),
                        seq,
                        messages,
                    },
                    Err(e) => Event::Note {
                        sid: sid.clone(),
                        text: format!("Could not catch up after the lost frames: {}", report(&e)),
                    },
                };
                if events.send(caught_up).await.is_err() {
                    return;
                }
            }
            _ => {
                let ev = Event::Frame {
                    sid: sid.clone(),
                    frame: Box::new(frame),
                };
                if events.send(ev).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// `history` on a connection of its own: the messages and their seq.
async fn history(dir: &std::path::Path, sid: &str) -> Result<(u64, Vec<Message>), LinkError> {
    let mut peer = connect_session(dir, sid).await?;
    let reply = tokio::time::timeout(ANSWER_WAIT, peer.call(Request::History, |_| {}))
        .await
        .map_err(|_elapsed| no_answer())??
        .unwrap_or_default();
    parse_history(&reply)
}

/// `{"seq": n, "messages": [...]}`. Each message is read on its own: one
/// this haest cannot read (a kind a newer haest added) is left out, as a
/// frame that does not read is, and the rest still catch the window up.
fn parse_history(reply: &Value) -> Result<(u64, Vec<Message>), LinkError> {
    let seq = reply["seq"].as_u64().ok_or(LinkError::HistoryWithoutSeq)?;
    let each: Vec<Value> = serde_json::from_value(reply["messages"].clone())
        .map_err(|source| LinkError::HistoryMessages { source })?;
    let messages = (each.into_iter())
        .filter_map(|m| serde_json::from_value(m).ok())
        .collect();
    Ok((seq, messages))
}

/// The wait for a reply ran out.
fn no_answer() -> LinkError {
    LinkError::NoAnswer {
        secs: ANSWER_WAIT.as_secs(),
    }
}

fn from_hello(sid: &str, hello: &Frame) -> Option<Found> {
    match &hello.body {
        Body::Wire(Outbound::Hello(hello)) => Some(Found {
            sid: sid.to_string(),
            session: hello.session.clone(),
            model: hello.model_spec.clone(),
            pid: hello.pid,
            access: hello.access,
            started_ms: 0,
        }),
        _ => None,
    }
}

fn why_not(e: &TransportError) -> String {
    match e {
        TransportError::Refused(why) => why.clone(),
        e => report(e),
    }
}

/// The control dir `haest ctl` uses: `--control-dir`, else what haest's own
/// settings say (`control_dir`, else `<data_dir>/control`), loaded exactly
/// as the `haest` command loads them.
pub async fn control_dir(flag: Option<PathBuf>) -> PathBuf {
    if let Some(dir) = flag {
        return dir;
    }
    let env: Vec<(String, String)> = std::env::vars().collect();
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let defaults = haest::settings::Settings::bare(cwd, &home);
    let no_flags: [(&str, &str); 0] = [];
    match haest::config::Loader::standard(defaults, env, no_flags)
        .load(&haest::workspace::RealFs)
        .await
    {
        Ok(loaded) => loaded.config.control_dir(),
        // A config that does not load: the default place.
        Err(_) => PathBuf::from(home).join(".local/share/haest/control"),
    }
}

#[cfg(test)]
mod tests;
