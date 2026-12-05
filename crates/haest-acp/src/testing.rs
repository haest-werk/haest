//! A [`Teller`] on a real connection for unit tests: what it tells goes
//! through the protocol crate's own transport to a client end, read back
//! as JSON.

use agent_client_protocol::{Agent, ByteStreams, v1::schema::SessionId};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use crate::{state::ClientCaps, tell::Teller};

/// The main session the tests' teller tells.
pub(crate) fn main_session() -> SessionId {
    SessionId::from("s")
}

/// One update the client was told: the session it is about, and the update.
pub(crate) type Told = (String, Value);

/// What the client was told while `drive` ran with a teller of
/// [`main_session`] for a client that takes `caps`, in order.
pub(crate) async fn telling(caps: ClientCaps, drive: impl AsyncFnOnce(&Teller)) -> Vec<Told> {
    let (ours, client) = tokio::io::duplex(1 << 20);
    let (read, write) = tokio::io::split(ours);
    let transport = ByteStreams::new(write.compat_write(), read.compat());
    Agent
        .v1()
        .connect_with(transport, async |conn| {
            let session = main_session();
            drive(&Teller {
                conn,
                session,
                caps,
            })
            .await;
            Ok(())
        })
        .await
        .unwrap();
    let mut lines = BufReader::new(client).lines();
    let mut told = Vec::new();
    while let Some(line) = lines.next_line().await.unwrap() {
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["method"] == "session/update" {
            let params = &message["params"];
            let session = params["sessionId"].as_str().unwrap_or_default();
            told.push((session.to_string(), params["update"].clone()));
        }
    }
    told
}
