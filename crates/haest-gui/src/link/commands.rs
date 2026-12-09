//! What the window asks of one haest ([`commands`]): each request written
//! in the order asked on one connection, without waiting for the reply
//! before it, each reply handed on as it comes.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use haest::session::{Body, Frame};
use haest::transport::{TransportError, UnixPeer, connect_session, reply_result};
use haest::wire::{Outbound, Request};
use serde_json::Value;
use tokio::{
    sync::mpsc,
    time::{Instant, timeout},
};

use super::{ANSWER_WAIT, Event, LinkError, Tag, Unsent, no_answer};

/// Where the window's requests to one haest go, in the order asked.
pub(super) type Asks = mpsc::UnboundedSender<(Request, Tag)>;

/// A request written and not yet answered.
struct Waiting {
    tag: Tag,
    /// When it has had its time ([`ANSWER_WAIT`]); None for a turn, whose
    /// reply comes when the turn ends.
    until: Option<Instant>,
}

/// What the window asks of `sid` (`asked`), each request written in the
/// order asked on one connection, opened at the first and again after it
/// fails, without waiting for the reply before it; each reply goes out as
/// it comes. A request the connection cannot take, and every one waiting
/// when it fails, is answered with why. When the connection does not open
/// (the socket refuses it, or haest says no `hello` in [`ANSWER_WAIT`]),
/// the request that opened it and every one asked by then are answered
/// [`LinkError::NotSent`]: nothing of them was written, so a turn's text
/// goes back to the composer; so is a request whose own write fails, and
/// those written before it are answered as the connection ended. One
/// that is not a turn and gets no reply in
/// [`ANSWER_WAIT`] is answered so; a turn's reply has no deadline once it
/// is written. Requests are taken one at a time: those asked while a
/// connection opens wait up to [`ANSWER_WAIT`] for it. Ends once `asked`
/// does.
pub(super) async fn commands(
    dir: Arc<PathBuf>,
    sid: String,
    mut asked: mpsc::UnboundedReceiver<(Request, Tag)>,
    events: async_channel::Sender<Event>,
) {
    let mut link = Commands {
        dir,
        sid,
        peer: None,
        waiting: HashMap::new(),
        events,
    };
    loop {
        let due = link.due();
        tokio::select! {
            next = asked.recv() => match next {
                Some((request, tag)) => {
                    if !link.ask(request, tag).await {
                        // Asked while it tried: none of it was written.
                        while let Ok((_, tag)) = asked.try_recv() {
                            link.not_sent(tag, Unsent::Behind).await;
                        }
                    }
                }
                None => return,
            },
            frame = async { link.peer.as_mut()?.recv().await }, if link.peer.is_some() => {
                link.heard(frame).await;
            }
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                link.late().await;
            }
        }
    }
}

/// One haest's requests from the window, on one connection.
struct Commands {
    dir: Arc<PathBuf>,
    sid: String,
    /// The connection, once a request opened it; None after it failed.
    peer: Option<UnixPeer>,
    /// The requests written and not answered yet, by id.
    waiting: HashMap<String, Waiting>,
    events: async_channel::Sender<Event>,
}

impl Commands {
    /// When the next request that is not a turn has had its time.
    fn due(&self) -> Option<Instant> {
        self.waiting.values().filter_map(|w| w.until).min()
    }

    /// `request` written, the connection opened first if need be. A
    /// connection that does not open, or a write that fails, answers it
    /// [`LinkError::NotSent`] with why; a failed write also answers every
    /// request waiting on that connection. False when the connection did
    /// not open.
    async fn ask(&mut self, request: Request, tag: Tag) -> bool {
        let turn = matches!(request, Request::Turn { .. });
        let peer = match &mut self.peer {
            Some(peer) => peer,
            None => {
                let opens = timeout(ANSWER_WAIT, connect_session(&self.dir, &self.sid));
                match opens.await {
                    Ok(Ok(peer)) => self.peer.insert(peer),
                    Ok(Err(source)) => {
                        self.not_sent(tag, Unsent::Connect { source }).await;
                        return false;
                    }
                    Err(_) => {
                        let secs = ANSWER_WAIT.as_secs();
                        self.not_sent(tag, Unsent::NoHello { secs }).await;
                        return false;
                    }
                }
            }
        };
        match peer.send(request).await {
            Ok(id) => {
                let until = (!turn).then(|| Instant::now() + ANSWER_WAIT);
                self.waiting.insert(id, Waiting { tag, until });
            }
            Err(source) => {
                // Its write failed: it never reached the haest. Those
                // written before it may have, and are answered as ended.
                self.peer = None;
                self.not_sent(tag, Unsent::Write { source }).await;
                self.fail_all().await;
            }
        }
        true
    }

    /// The request `tag` names never reached the haest, for `source`.
    async fn not_sent(&self, tag: Tag, source: Unsent) {
        self.reply(tag, Err(LinkError::NotSent { source })).await;
    }

    /// What the connection said: a reply goes to its request's asker; its
    /// end answers every request waiting.
    async fn heard(&mut self, frame: Option<Result<Frame, TransportError>>) {
        match frame {
            Some(Ok(frame)) => {
                if let Body::Wire(Outbound::Reply(r)) = &frame.body
                    && let Some(w) = self.waiting.remove(&r.id)
                {
                    let result = reply_result(r).map_err(LinkError::from);
                    self.reply(w.tag, result).await;
                }
            }
            Some(Err(TransportError::NotAFrame(_))) => {}
            Some(Err(_)) | None => {
                self.peer = None;
                self.fail_all().await;
            }
        }
    }

    /// The requests that had their time are answered so.
    async fn late(&mut self) {
        let now = Instant::now();
        let late: Vec<String> = (self.waiting.iter())
            .filter(|(_, w)| w.until.is_some_and(|until| until <= now))
            .map(|(id, _)| id.clone())
            .collect();
        for id in late {
            if let Some(w) = self.waiting.remove(&id) {
                self.reply(w.tag, Err(no_answer())).await;
            }
        }
    }

    /// Every request waiting is answered: the connection ended first.
    async fn fail_all(&mut self) {
        let waiting: Vec<Waiting> = self.waiting.drain().map(|(_, w)| w).collect();
        for w in waiting {
            let ended = LinkError::Transport {
                source: TransportError::Ended,
            };
            self.reply(w.tag, Err(ended)).await;
        }
    }

    /// The request `tag` names got `result`.
    async fn reply(&self, tag: Tag, result: Result<Option<Value>, LinkError>) {
        let reply = Event::Reply {
            sid: self.sid.clone(),
            tag,
            result,
        };
        let _ = self.events.send(reply).await;
    }
}
