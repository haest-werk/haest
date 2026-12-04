//! An MCP server for haest to start (`--mcp-config`): a shell script that
//! speaks just enough MCP over stdio (one tool, `pid`, answering with its
//! process id), writes its pid as it starts, and notes each SIGINT and
//! SIGTERM it gets before it ends by it, as a server with no handler of its
//! own would.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::json;

use super::{Home, reaped::Found};

/// What the server does once its stdin closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnEof {
    /// It ends, as MCP's stdio transport asks.
    Ends,
    /// It runs on until a signal ends it.
    RunsOn,
}

/// The server `fake`: its config file, where it writes its pid, and where
/// it notes the signals it gets.
pub(crate) struct McpServer {
    config: PathBuf,
    pid: PathBuf,
    signals: PathBuf,
}

/// Its one tool, as haest names it.
pub(crate) const PID_TOOL: &str = "mcp__fake__pid";

impl McpServer {
    /// The server, its files in `home`.
    pub(crate) fn new(home: &Home, on_eof: OnEof) -> Self {
        let pid = home.0.join("mcp.pid");
        let signals = home.0.join("mcp.signals");
        let run_on = match on_eof {
            OnEof::Ends => "",
            OnEof::RunsOn => "while :; do sleep 0.1; done",
        };
        let script = format!(
            r#"trap 'echo INT >> "{signals}"; exit 130' INT
trap 'echo TERM >> "{signals}"; exit 143' TERM
echo $$ > "{pid}.new" && mv "{pid}.new" "{pid}"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":"2025-06-18","capabilities":{{"tools":{{}}}},"serverInfo":{{"name":"fake","version":"1"}}}}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"tools":[{{"name":"pid","inputSchema":{{"type":"object"}}}}]}}}}\n' "$id" ;;
    *'"tools/call"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"content":[{{"type":"text","text":"%s"}}]}}}}\n' "$id" "$$" ;;
  esac
done
{run_on}
"#,
            signals = signals.display(),
            pid = pid.display(),
        );
        let config = json!({"mcpServers": {"fake": {
            "command": "/bin/sh",
            "args": ["-c", script],
            "env": {"PATH": "/usr/bin:/bin"},
        }}});
        let path = home.0.join("mcp.json");
        std::fs::write(&path, config.to_string()).unwrap();
        Self {
            config: path,
            pid,
            signals,
        }
    }

    /// The flag that has haest start it.
    pub(crate) fn flag(&self) -> String {
        format!("--mcp-config={}", self.config.display())
    }

    /// Its process, once it has started (30 s at most).
    pub(crate) fn process(&self) -> Found {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let pid = std::fs::read_to_string(&self.pid).ok();
            if let Some(found) = pid
                .and_then(|p| p.trim().parse().ok())
                .and_then(Found::read)
            {
                return found;
            }
            assert!(Instant::now() < deadline, "the MCP server never started");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The signals it got so far, one name a line.
    pub(crate) fn signals(&self) -> String {
        std::fs::read_to_string(&self.signals).unwrap_or_default()
    }
}
