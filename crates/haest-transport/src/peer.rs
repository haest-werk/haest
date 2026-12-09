//! [`Peer`]: the other end of a connection, the side that asks: requests
//! out, frames in. What `haest ctl` drives a session with; a parent process
//! or a test can use it over any line source and sink.

use haest_session::{Body, Frame};
use haest_wire::{Access, Inbound, Outbound, RETRY_LATER, Reply, Request, UNREAD};
use serde_json::Value;

use crate::{LineSink, LineSource, TransportError};

/// A connection from the asking side. [`start`](Self::start) reads the
/// `hello`; then [`call`](Self::call) sends a request and reads up to its
/// reply, or [`send`](Self::send) and [`recv`](Self::recv) do it a frame at
/// a time.
///
/// A line it cannot read as a frame (a newer wire's frame type, say) is
/// [`TransportError::NotAFrame`] from `recv`, and skipped by `call`: the
/// connection goes on.
pub struct Peer<S, K> {
    source: S,
    sink: K,
    hello: Frame,
    next_id: u64,
}

/// The `hello` it was greeted with (its token, if any, redacted) and the
/// last request id; never the source or the sink.
impl<S, K> std::fmt::Debug for Peer<S, K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Peer")
            .field("hello", &self.hello)
            .field("next_id", &self.next_id)
            .finish_non_exhaustive()
    }
}

impl<S: LineSource, K: LineSink> Peer<S, K> {
    /// The connection over `source` and `sink`, once its `hello` is read.
    ///
    /// # Errors
    ///
    /// [`TransportError::Ended`] when it ends first,
    /// [`TransportError::NotAFrame`] when the first line is not a frame,
    /// [`TransportError::NotHello`] when it is another frame, or a read
    /// error.
    pub async fn start(mut source: S, sink: K) -> Result<Self, TransportError> {
        let line = source.next_line().await.ok_or(TransportError::Ended)??;
        let hello = frame(&line)?;
        if !matches!(hello.body, Body::Wire(Outbound::Hello(_))) {
            return Err(TransportError::NotHello);
        }
        Ok(Self {
            source,
            sink,
            hello,
            next_id: 0,
        })
    }

    /// The `hello` frame: the session, its model, its process, this
    /// connection's access.
    pub fn hello(&self) -> &Frame {
        &self.hello
    }

    /// What this connection may do, as the `hello` said.
    pub fn access(&self) -> Access {
        match &self.hello.body {
            Body::Wire(Outbound::Hello(hello)) => hello.access,
            _ => Access::Watch,
        }
    }

    /// Send `request` with an id of its own; that id.
    ///
    /// # Errors
    ///
    /// The write failed, or [`TransportError::Encode`].
    pub async fn send(&mut self, request: Request) -> Result<String, TransportError> {
        self.next_id += 1;
        let id = self.next_id.to_string();
        let line = serde_json::to_string(&Inbound::new(id.clone(), request))
            .map_err(TransportError::Encode)?;
        self.sink.send_line(line).await?;
        Ok(id)
    }

    /// The next frame; None once the connection ended.
    pub async fn recv(&mut self) -> Option<Result<Frame, TransportError>> {
        Some(self.source.next_line().await?.and_then(|line| frame(&line)))
    }

    /// Send `request` and read up to its reply, each frame before it handed
    /// to `each`; the reply's result.
    ///
    /// # Errors
    ///
    /// [`TransportError::Refused`] with the other end's reason
    /// ([`TransportError::RetryLater`] when it may take it later,
    /// [`TransportError::Unread`] when a turn came back unread because no
    /// turn read it),
    /// [`TransportError::Ended`] when the connection ended first, or a read
    /// or write error.
    pub async fn call(
        &mut self,
        request: Request,
        mut each: impl FnMut(&Frame),
    ) -> Result<Option<Value>, TransportError> {
        let id = self.send(request).await?;
        loop {
            let frame = match self.recv().await.ok_or(TransportError::Ended)? {
                Ok(frame) => frame,
                Err(TransportError::NotAFrame(_)) => continue,
                Err(e) => return Err(e),
            };
            match &frame.body {
                Body::Wire(Outbound::Reply(reply)) if reply.id == id => return reply_result(reply),
                _ => each(&frame),
            }
        }
    }
}

/// What `reply` says of its request, as [`Peer::call`] returns it: its
/// result when it was done, else the refusal it is. For a peer that reads
/// its replies itself ([`Peer::send`], [`Peer::recv`]): several requests in
/// flight on one connection.
///
/// # Errors
///
/// [`TransportError::RetryLater`], [`TransportError::Unread`] or
/// [`TransportError::Refused`], with the other end's reason.
pub fn reply_result(reply: &Reply) -> Result<Option<Value>, TransportError> {
    let why = || reply.error.clone().unwrap_or_default();
    match (reply.ok, reply.code.as_deref()) {
        (true, _) => Ok(reply.result.clone()),
        (false, Some(RETRY_LATER)) => Err(TransportError::RetryLater(why())),
        (false, Some(UNREAD)) => Err(TransportError::Unread(why())),
        (false, _) => Err(TransportError::Refused(why())),
    }
}

fn frame(line: &str) -> Result<Frame, TransportError> {
    serde_json::from_str(line).map_err(TransportError::NotAFrame)
}
