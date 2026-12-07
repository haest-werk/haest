//! What the terminal asks the session as it attaches, for its first frame.

use haest::{
    session::{Body, Frame},
    transport::{TransportError, UnixPeer},
    wire::{Outbound, Request, Snapshot, State},
};
use serde::Deserialize;

use super::{Alone, Catching, Earlier, Host};
use crate::ctl::ANSWER_WAIT;

/// Asks the session `peer` is attached to (one `host` runs) how it stands
/// (its snapshot, an answer it gives at once), then its history (only when
/// it is idle), then its stream from the start of the ring: the first
/// frame, catching.
///
/// # Errors
///
/// The connection's, when a request cannot be sent or the snapshot's
/// reply cannot be read. A snapshot refused or not answered in
/// [`ANSWER_WAIT`] is no error: the first frame draws the ring alone.
pub(in crate::attach) async fn ask(
    peer: &mut UnixPeer,
    host: Host,
) -> Result<Catching, TransportError> {
    let asked = tokio::time::timeout(ANSWER_WAIT, peer.call(Request::Snapshot, |_| {})).await;
    let read = match asked {
        Ok(Ok(result)) => result.and_then(|r| Snapshot::deserialize(r).ok()),
        Ok(Err(TransportError::Refused(_) | TransportError::RetryLater(_))) | Err(_) => None,
        Ok(Err(e)) => return Err(e),
    };
    let history = match not_asked(read.as_ref().map(|now| now.state)) {
        None => Earlier::Asked(peer.send(Request::History).await?),
        Some(why) => Earlier::Missing(why),
    };
    let request = Request::Events {
        after: 0,
        follow: true,
    };
    let events = peer.send(request).await?;
    let hello = peer.hello();
    let now = read.unwrap_or_else(|| as_hello_says(hello));
    Ok(Catching::new(hello.sid.clone(), now, host, history, events))
}

/// Why the history is not asked of a session whose snapshot said `state`
/// (None: not read); None when it is asked. The session gives it only when
/// nothing holds it: a turn, or other work (the human's /compact), which
/// is no turn.
pub(super) fn not_asked(state: Option<State>) -> Option<Alone> {
    match state {
        Some(State::Idle) => None,
        Some(State::Running) => Some(Alone::Running),
        Some(_) => Some(Alone::Busy),
        None => Some(Alone::Unknown),
    }
}

/// What a `hello` says of the conversation: its session and model.
fn as_hello_says(hello: &Frame) -> Snapshot {
    let mut now = Snapshot::default();
    if let Body::Wire(Outbound::Hello(hello)) = &hello.body {
        (now.session, now.model_spec) = (hello.session.clone(), hello.model_spec.clone());
    }
    now
}
