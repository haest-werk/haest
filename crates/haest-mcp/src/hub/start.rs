//! Starting one server: reach it (stdio, HTTP, or a host's own transport),
//! `initialize`, list its tools, and name them apart from the tools already held.

use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

use haest_core::{ChildEnv, ToolRef};
use rmcp::{
    RoleClient, ServiceExt,
    model::{ClientCapabilities, ClientConfig, Implementation},
    transport::IntoTransport,
};

use super::{CLOSE_TIMEOUT, Client, McpStartError, Server};
use crate::{
    config::{McpServerConfig, McpTransport},
    tool::{McpTool, unique_tool_name},
    transport,
};

/// A server that answered, its tools listed but not yet named.
pub(super) struct Started {
    client: Client,
    pub(super) listed: Vec<rmcp::model::Tool>,
}

/// Keep `started` beside `servers`, each of its tools named apart from every
/// tool already held: two servers or tools that differ only in characters a
/// provider rejects, or past the 64th, never share a name. Each call to one
/// of them fails after `call_timeout`; the ones `interactive` names (by the
/// server's names) are [`interactive`](haest_core::Tool::interactive).
pub(super) fn admit(
    servers: &mut Vec<Server>,
    name: &str,
    started: Started,
    call_timeout: Duration,
    interactive: &BTreeSet<String>,
) {
    let mut taken: HashSet<String> = servers
        .iter()
        .flat_map(|s| s.tools.iter().map(|t| t.name().to_string()))
        .collect();
    let peer = started.client.peer().clone();
    let tools = started
        .listed
        .into_iter()
        .map(|t| {
            let unique = unique_tool_name(name, &t.name, &taken);
            taken.insert(unique.clone());
            let asks = interactive.contains(t.name.as_ref());
            let tool = McpTool::new(name, unique, t, peer.clone())
                .with_timeout(call_timeout)
                .with_interactive(asks);
            ToolRef::new(tool)
        })
        .collect();
    servers.push(Server {
        name: name.to_string(),
        client: started.client,
        tools,
    });
}

pub(super) async fn close_quietly(mut client: Client) {
    let _ = client.close_with_timeout(CLOSE_TIMEOUT).await;
}

/// Initialize, then list the tools, each within `wait`; a failure closes what
/// was opened.
pub(super) async fn start<T, E, A>(transport: T, wait: Duration) -> Result<Started, McpStartError>
where
    T: IntoTransport<RoleClient, E, A>,
    E: std::error::Error + Send + Sync + 'static,
{
    let info = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("haest", "1"),
    );
    let client = tokio::time::timeout(wait, info.serve(transport))
        .await
        .map_err(|_elapsed| McpStartError::InitializeTimedOut(wait))?
        .map_err(|e| McpStartError::Initialize(e.into()))?;
    let listed = tokio::time::timeout(wait, client.peer().list_all_tools()).await;
    let listed = match listed {
        Ok(Ok(tools)) => tools,
        Ok(Err(e)) => {
            close_quietly(client).await;
            return Err(McpStartError::ListTools(e.into()));
        }
        Err(_) => {
            close_quietly(client).await;
            return Err(McpStartError::ListToolsTimedOut(wait));
        }
    };
    Ok(Started { client, listed })
}

/// Reach the server `cfg` names (a stdio one with `handed` as its base
/// environment), then [`start`] it within `wait`.
pub(super) async fn start_config(
    cfg: &McpServerConfig,
    handed: &ChildEnv,
    wait: Duration,
) -> Result<Started, McpStartError> {
    match &cfg.transport {
        McpTransport::Stdio(s) => {
            let child = transport::stdio(&s.command, &s.args, handed, &s.env, s.cwd.as_deref())?;
            start(child, wait).await
        }
        McpTransport::Http(h) => start(transport::http(&h.url, &h.headers)?, wait).await,
    }
}
