//! `haest acp` driven by the Agent Client Protocol's own client, as an editor
//! drives it: the binary a child on pipes, against a model on a local socket.

#[path = "acp/call_ids.rs"]
mod call_ids;
#[path = "acp/caps.rs"]
mod caps;
#[path = "acp/permission.rs"]
mod permission;
#[path = "acp/sessions.rs"]
mod sessions;
#[path = "acp/subagents.rs"]
mod subagents;
mod support;

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use agent_client_protocol::{
    ByteStreams, Client, Error, on_receive_notification, on_receive_request,
    schema::ProtocolVersion,
    v1::{
        ConnectionTo,
        schema::{
            CancelNotification, CloseSessionRequest, ContentBlock, InitializeRequest,
            LoadSessionRequest, NewSessionRequest, PermissionOptionKind, PromptRequest,
            RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
            SelectedPermissionOutcome, SessionId, SessionNotification, StopReason, TextContent,
        },
    },
};
use serde_json::Value;
use support::{FakeModel, Home, LOCAL_KEY, Reply, bash, reaped::ReapedAsync, teaches_anvil};
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

/// What the client was told: an update (as JSON, the way it travelled) and
/// the session it is about, or a permission request (allowed once).
#[derive(Debug)]
enum Seen {
    Update(Value, String),
    Asked(Value),
}

/// What reached the client, read by the test as it goes.
struct Told(mpsc::UnboundedReceiver<Seen>);

impl Told {
    /// Everything up to and including the first `stop` matches.
    async fn until(&mut self, stop: impl Fn(&Seen) -> bool) -> Vec<Seen> {
        let mut seen = Vec::new();
        loop {
            let next = tokio::time::timeout(Duration::from_secs(20), self.0.recv()).await;
            let Ok(Some(s)) = next else {
                panic!("nothing more told; seen: {seen:#?}");
            };
            let done = stop(&s);
            seen.push(s);
            if done {
                return seen;
            }
        }
    }

    /// What is in hand now.
    fn drain(&mut self) -> Vec<Seen> {
        std::iter::from_fn(|| self.0.try_recv().ok()).collect()
    }
}

fn kind(s: &Seen) -> &str {
    match s {
        Seen::Update(u, _) => u["sessionUpdate"].as_str().unwrap_or_default(),
        Seen::Asked(_) => "permission",
    }
}

fn updates<'a>(seen: &'a [Seen], of: &str) -> Vec<&'a Value> {
    let of_kind = seen.iter().filter(|s| kind(s) == of);
    of_kind
        .filter_map(|s| match s {
            Seen::Update(u, _) => Some(u),
            Seen::Asked(_) => None,
        })
        .collect()
}

/// The text the agent's message chunks said, in order.
fn said(seen: &[Seen]) -> String {
    let chunks = updates(seen, "agent_message_chunk");
    chunks
        .iter()
        .filter_map(|u| u["content"]["text"].as_str())
        .collect()
}

fn text(t: &str) -> Vec<ContentBlock> {
    vec![ContentBlock::Text(TextContent::new(t))]
}

/// The flags of a run with Bash on.
const BASH: &[&str] = &["--tools", "bash"];

/// `haest acp` on the [`FakeModel`] in `home`'s project, the real disk,
/// `flags` added (the tools it has: [`BASH`]); `drive` runs as the client,
/// its permission requests allowed once.
async fn with_haest<F>(home: &Home, flags: &[&str], drive: F)
where
    F: AsyncFnOnce(ConnectionTo<agent_client_protocol::Agent>, Told, PathBuf) -> Result<(), Error>,
{
    let mut args = vec!["acp", "-m", "local:m", "--workspace", "real"];
    args.extend_from_slice(flags);
    let mut cmd = tokio::process::Command::from(home.command(&args));
    // Killed with the Bash it runs, however the test ends.
    let mut child = ReapedAsync(
        cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap(),
    );
    let to_haest = child.stdin.take().unwrap().compat_write();
    let from_haest = child.stdout.take().unwrap().compat();
    let (tx, rx) = mpsc::unbounded_channel();
    let asked = tx.clone();
    let cwd = std::fs::canonicalize(home.0.join("w")).unwrap();

    let run = Client
        .v1()
        .on_receive_notification(
            async move |n: SessionNotification, _cx| {
                let update = serde_json::to_value(&n.update).unwrap();
                let _ = tx.send(Seen::Update(update, n.session_id.0.to_string()));
                Ok(())
            },
            on_receive_notification!(),
        )
        .on_receive_request(
            async move |req: RequestPermissionRequest, responder, _cx| {
                let _ = asked.send(Seen::Asked(serde_json::to_value(&req).unwrap()));
                let once = req
                    .options
                    .iter()
                    .find(|o| o.kind == PermissionOptionKind::AllowOnce)
                    .map(|o| o.option_id.clone())
                    .expect("an allow-once option");
                responder.respond(RequestPermissionResponse::new(
                    RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(once)),
                ))
            },
            on_receive_request!(),
        )
        .connect_with(ByteStreams::new(to_haest, from_haest), async move |cx| {
            drive(cx, Told(rx), cwd).await
        });
    match tokio::time::timeout(Duration::from_secs(60), run).await {
        Ok(done) => done.unwrap(),
        Err(_) => panic!("the client did not finish in 60 s"),
    }
    // The editor closes the pipes; haest ends its sessions and exits.
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await;
    assert!(status.unwrap().unwrap().success());
}

/// A client that takes nothing optional.
fn v1() -> InitializeRequest {
    InitializeRequest::new(ProtocolVersion::V1)
}

/// `init`, session/new and one prompt saying `ask`: what the client was
/// told by the time the prompt answered.
async fn one_prompt(
    cx: &ConnectionTo<agent_client_protocol::Agent>,
    told: &mut Told,
    cwd: &Path,
    init: InitializeRequest,
    ask: &str,
) -> Result<Vec<Seen>, Error> {
    cx.send_request(init).block_task().await?;
    let sid = cx
        .send_request(NewSessionRequest::new(cwd))
        .block_task()
        .await?
        .session_id;
    cx.send_request(PromptRequest::new(sid, text(ask)))
        .block_task()
        .await?;
    Ok(told.drain())
}
