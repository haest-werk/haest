//! Real child processes (`/bin/sh`), no network.

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use haest_core::ChildEnv;

use super::*;

/// A fresh directory under the system temp dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("haest-mcp-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sh(name: &str, script: &str, dir: &TempDir, env: &[(&str, &str)]) -> McpServerConfig {
    let stdio = env.iter().fold(
        McpTransport::stdio("/bin/sh")
            .with_args(["-c", script])
            .with_cwd(&dir.0),
        |s, (k, v)| s.with_env_var(*k, *v),
    );
    McpServerConfig::new(name, stdio)
}

/// The smallest MCP server sh can be: one tool, `pid`, answering with the server's process id.
const SH_SERVER: &str = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"sh","version":"1"}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"pid","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s"}]}}\n' "$id" "$$" ;;
  esac
done
"#;

/// [`SH_SERVER`], noting each SIGTERM it gets in the file `signals` (and
/// ending), then doing `at_eof` once its stdin closes ("": it ends).
fn noting(signals: &str, at_eof: &str) -> String {
    format!("trap 'echo TERM >> {signals}; exit 0' TERM\n{SH_SERVER}\n{at_eof}\n")
}

/// What a server does at EOF to run on: a child in its group, waited for.
const RUN_ON: &str = "sleep 300 & echo $! > child; wait";

fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Waits ([`SETTLE`] at most) until `pid` is gone: whether it went.
async fn gone(pid: &str) -> bool {
    let gone = async {
        while alive(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(SETTLE, gone).await.is_ok()
}

/// The pid the server `name`'s `pid` tool answers with.
async fn pid_of(hub: &McpHub, name: &str) -> String {
    let tool = format!("mcp__{name}__pid");
    let tool = hub.tools().into_iter().find(|t| t.name() == tool).unwrap();
    tool.execute(JsonMap::new(), &ctx()).await.unwrap().content
}

fn read(dir: &TempDir, file: &str) -> String {
    std::fs::read_to_string(dir.0.join(file)).unwrap_or_default()
}

/// A stdio server leads a process group of its own: the terminal's Ctrl+C,
/// which goes to haest's group, never reaches it.
#[tokio::test]
async fn a_stdio_server_leads_a_process_group_of_its_own() {
    let dir = TempDir::new();
    let hub = McpHub::new().with_env(std::env::vars().collect());
    hub.connect(&[sh("local", SH_SERVER, &dir, &[])]).await;
    let pid = pid_of(&hub, "local").await;
    let group = std::process::Command::new("ps")
        .args(["-o", "pgid=", "-p", &pid])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&group.stdout).trim(), pid);
    hub.close().await;
}

/// A tool its server's config names interactive is one (T142); the
/// server's other tools, and every tool by default, are not.
#[tokio::test]
async fn a_tool_its_config_names_interactive_is_interactive() {
    let dir = TempDir::new();
    let hub = McpHub::new();
    let asks = sh("asks", SH_SERVER, &dir, &[]).with_interactive_tools(["pid"]);
    let plain = sh("plain", SH_SERVER, &dir, &[]).with_interactive_tools(["other"]);
    hub.connect(&[asks, plain]).await;
    let interactive: Vec<(String, bool)> = (hub.tools().iter())
        .map(|t| (t.name().to_string(), t.interactive()))
        .collect();
    assert_eq!(
        interactive,
        [
            ("mcp__asks__pid".into(), true),
            ("mcp__plain__pid".into(), false)
        ]
    );
    hub.close().await;
}

/// Closing is MCP's stdio shutdown, to the server's whole group: its stdin
/// closes; one that runs on gets SIGTERM, and what it started goes with it.
#[tokio::test]
async fn closing_a_server_that_runs_on_past_its_stdin_sends_its_group_sigterm() {
    let dir = TempDir::new();
    let hub = McpHub::new().with_env(std::env::vars().collect());
    let server = noting("signals", RUN_ON);
    hub.connect(&[sh("local", &server, &dir, &[])]).await;
    let pid = pid_of(&hub, "local").await;
    hub.close().await;
    assert!(!alive(&pid), "the server outlived close");
    assert!(
        gone(read(&dir, "child").trim()).await,
        "its child outlived it"
    );
    assert_eq!(read(&dir, "signals"), "TERM\n");
}

/// One that ignores SIGTERM too gets SIGKILL, with all it started.
#[tokio::test]
async fn closing_a_server_that_ignores_sigterm_kills_its_group() {
    let dir = TempDir::new();
    let hub = McpHub::new().with_env(std::env::vars().collect());
    let server = format!("{SH_SERVER}\ntrap '' TERM; {RUN_ON}\n");
    hub.connect(&[sh("local", &server, &dir, &[])]).await;
    let pid = pid_of(&hub, "local").await;
    hub.close().await;
    assert!(!alive(&pid), "the server outlived close");
    assert!(
        gone(read(&dir, "child").trim()).await,
        "its child outlived it"
    );
}

/// A server that stops reading its stdin while a call is written to it
/// (4 MiB, far past what the pipe holds) still ends on close: the stuck
/// write holds the connection's writer, so the close shuts the pipe itself
/// and goes on to SIGTERM, never waiting on that writer.
#[tokio::test]
async fn closing_a_server_that_stopped_reading_mid_call_still_ends_it() {
    let dir = TempDir::new();
    let hub = McpHub::new().with_env(std::env::vars().collect());
    // Once its tools are listed it reads the first bytes of what comes
    // next, says so, and never reads again.
    let listed = r#"]}}\n' "$id" ;;"#;
    assert!(SH_SERVER.contains(listed));
    let deaf = r#"]}}\n' "$id"; head -c 1 > /dev/null; echo > started; exec sleep 300 ;;"#;
    let server = format!("echo $$ > pid\n{}", SH_SERVER.replace(listed, deaf));
    hub.connect(&[sh("local", &server, &dir, &[])]).await;
    assert!(hub.failures().is_empty(), "{:?}", hub.failures());
    let pid = read(&dir, "pid").trim().to_string();
    let tool = hub.tools().into_iter().next().unwrap();
    let big = input(json!({"text": "x".repeat(4 << 20)}));
    let call = tokio::spawn(async move { tool.execute(big, &ctx()).await });
    let started = async {
        while !dir.0.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let writing = tokio::time::timeout(SETTLE, started).await;
    assert!(writing.is_ok(), "the call never reached the server");
    hub.close().await;
    assert!(!alive(&pid), "the server outlived close");
    call.abort();
}

/// A host's `end_children` ends a stdio server as close does, stdin
/// first: one that ends then gets no signal, one that runs on SIGTERM.
/// In a copy of this test binary: the call marks the whole process ending.
#[test]
fn end_children_ends_a_stdio_server_stdin_first() {
    if !haest_core::testing::in_a_copy(
        "hub::tests::stdio::end_children_ends_a_stdio_server_stdin_first",
    ) {
        return;
    }
    // Its workers reap the servers while `end_children` blocks.
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let dir = TempDir::new();
        let hub = McpHub::new().with_env(std::env::vars().collect());
        let ends = sh("ends", &noting("ends.signals", ""), &dir, &[]);
        let runs_on = sh("runs_on", &noting("runs_on.signals", RUN_ON), &dir, &[]);
        hub.connect(&[ends, runs_on]).await;
        let pids = [pid_of(&hub, "ends").await, pid_of(&hub, "runs_on").await];
        let grace = Duration::from_secs(1);
        tokio::task::spawn_blocking(move || haest_core::children::end_children(grace))
            .await
            .unwrap();
        for pid in &pids {
            assert!(gone(pid).await, "{pid} outlived end_children");
        }
        assert_eq!(
            read(&dir, "ends.signals"),
            "",
            "it was not asked by its stdin"
        );
        assert_eq!(read(&dir, "runs_on.signals"), "TERM\n");
    });
}

#[tokio::test]
async fn a_stdio_server_answers_calls_and_its_process_ends_on_close() {
    let dir = TempDir::new();
    // The server script runs sed: it needs a PATH, handed in like a host would.
    let hub = McpHub::new().with_env(std::env::vars().collect());
    hub.connect(&[sh("local", SH_SERVER, &dir, &[])]).await;
    assert!(hub.failures().is_empty(), "{:?}", hub.failures());
    let tools = hub.tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name(), "mcp__local__pid");
    let out = tools[0].execute(JsonMap::new(), &ctx()).await.unwrap();
    let pid = out.content;
    assert!(alive(&pid), "the server is not running while connected");
    hub.close().await;
    assert!(!alive(&pid), "the server process outlived close");
}

#[tokio::test]
async fn a_stdio_server_process_ends_when_the_hub_is_dropped_though_its_tools_are_held() {
    let dir = TempDir::new();
    let hub = McpHub::new().with_env(std::env::vars().collect());
    hub.connect(&[sh("local", SH_SERVER, &dir, &[])]).await;
    // A loop still holds the tools it was handed when the host drops the hub.
    let tools = hub.tools();
    let pid = tools[0]
        .execute(JsonMap::new(), &ctx())
        .await
        .unwrap()
        .content;
    assert!(alive(&pid), "the server is not running while connected");
    drop(hub);
    // Dropping does not wait: the kill lands on the runtime shortly after.
    let gone = async {
        while alive(&pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    assert!(
        tokio::time::timeout(SETTLE, gone).await.is_ok(),
        "the server process outlived the hub"
    );
    assert!(tools[0].execute(JsonMap::new(), &ctx()).await.is_err());
}

/// `McpHub::new` hands a stdio server no PATH: a server named by a bare
/// command that is not in the system's default directories must fail saying
/// so, never as a bare "not found".
#[tokio::test]
async fn a_bare_command_with_no_path_handed_fails_naming_the_missing_path() {
    let bare = || {
        [McpServerConfig::new(
            "bare",
            McpTransport::stdio("haest-no-such-mcp-server"),
        )]
    };
    let hub = McpHub::new();
    hub.connect(&bare()).await;
    let failures = hub.failures();
    let error = failures[0].error();
    assert!(
        matches!(error, McpStartError::NotOnPath { .. }),
        "the missing PATH goes unnamed: {error:?}"
    );
    // With a PATH handed in, a missing program is only missing.
    let path = ChildEnv::new([("PATH", "/usr/bin:/bin")]);
    let hub = McpHub::new().with_env(path);
    hub.connect(&bare()).await;
    let failures = hub.failures();
    let error = failures[0].error();
    assert!(matches!(error, McpStartError::Spawn { .. }), "{error:?}");
}

#[tokio::test]
async fn a_stdio_server_runs_in_its_cwd_with_the_handed_env_and_its_own_and_nothing_else() {
    let dir = TempDir::new();
    // Not an MCP server: it records what it was given and exits, so connecting fails.
    let script =
        r#"printf '%s|%s|%s|%s' "$HAEST_MCP_TEST" "$(pwd -P)" "$HANDED" "${HOME-unset}" > seen"#;
    let hub = McpHub::new().with_env(ChildEnv::new([("HANDED", "h")]));
    hub.connect(&[sh("probe", script, &dir, &[("HAEST_MCP_TEST", "v")])])
        .await;
    assert_eq!(hub.failures()[0].name(), "probe");
    let seen = std::fs::read_to_string(dir.0.join("seen")).unwrap();
    assert_eq!(seen, format!("v|{}|h|unset", dir.0.display()));
}
