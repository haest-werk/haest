use super::*;
use haest_core::{fs::MemFs, testing::assert_causes_said_once};
use serde_json::json;

const CWD: &str = "/p";

fn fs_with(config: Value) -> MemFs {
    MemFs::from_files([("/p/.mcp.json", config.to_string())])
}

fn no_vars(_: &str) -> Option<String> {
    None
}

async fn load(fs: &MemFs) -> Result<ProjectMcp, McpConfigError> {
    load_project_mcp_config(fs, Path::new(CWD), &no_vars).await
}

#[tokio::test]
async fn reads_stdio_and_http_servers_in_claude_code_format() {
    let fs = fs_with(json!({
        "mcpServers": {
            "local": {"command": "node", "args": ["s.js"], "env": {"A": "1"}},
            "remote": {"type": "http", "url": "https://x/mcp", "headers": {"H": "v"}},
            "junk": {"nothing": true},
        }
    }));
    let cfg = load(&fs).await.unwrap().servers;
    let names: Vec<_> = cfg.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["local", "remote"]);
    assert_eq!(
        cfg[0].transport,
        McpTransport::Stdio(StdioTransport {
            command: "node".into(),
            args: vec!["s.js".into()],
            env: BTreeMap::from([("A".into(), "1".into())]),
            cwd: Some(PathBuf::from(CWD)),
        })
    );
    assert_eq!(
        cfg[1].transport,
        McpTransport::Http(HttpTransport {
            url: "https://x/mcp".into(),
            headers: BTreeMap::from([("H".into(), "v".into())]),
        })
    );
}

/// haest's own `interactiveTools` on a server names the tools that ask the
/// human and return before the answer (T142); absent, none; not a list of
/// strings, the server is refused, naming the key.
#[tokio::test]
async fn interactive_tools_are_read_from_a_server_entry() {
    let fs = fs_with(json!({
        "mcpServers": {
            "rclaude": {"type": "http", "url": "https://x/mcp", "interactiveTools": ["dialog"]},
            "plain": {"command": "node"},
        }
    }));
    let cfg = load(&fs).await.unwrap().servers;
    // By name: the file's order is serde_json's to keep or not.
    let server = |name: &str| cfg.iter().find(|s| s.name == name).unwrap();
    let dialog = BTreeSet::from(["dialog".into()]);
    assert_eq!(server("rclaude").interactive_tools, dialog);
    assert!(server("plain").interactive_tools.is_empty());

    let bad = fs_with(json!({"mcpServers": {"s": {"command": "x", "interactiveTools": "dialog"}}}));
    let err = load(&bad).await.unwrap_err().to_string();
    assert!(
        err.contains("\"interactiveTools\" must be an array of strings"),
        "{err}"
    );
}

/// Claude Code's expansion: `${VAR}` and `${VAR:-default}` in command, args,
/// env, url and headers values. An unset variable with no default is passed
/// as written, and the host is told which server names it.
#[tokio::test]
async fn variables_are_filled_in_where_claude_code_fills_them() {
    let fs = fs_with(json!({
        "mcpServers": {
            "local": {
                "command": "${BIN:-node}",
                "args": ["--root", "${ROOT}"],
                "env": {"TOKEN": "${TOKEN}", "LEFT": "${NOPE}"},
            },
            "remote": {
                "url": "${BASE:-https://api.example.com}/mcp",
                "headers": {"Authorization": "Bearer ${TOKEN}"},
            },
        }
    }));
    let vars = |name: &str| match name {
        "ROOT" => Some("/srv".to_string()),
        "TOKEN" => Some("t0k".to_string()),
        _ => None,
    };
    let got = load_project_mcp_config(&fs, Path::new(CWD), &vars)
        .await
        .unwrap();
    assert_eq!(
        got.servers[0].transport,
        McpTransport::Stdio(StdioTransport {
            command: "node".into(),
            args: vec!["--root".into(), "/srv".into()],
            env: BTreeMap::from([
                ("LEFT".into(), "${NOPE}".into()),
                ("TOKEN".into(), "t0k".into()),
            ]),
            cwd: Some(PathBuf::from(CWD)),
        })
    );
    assert_eq!(
        got.servers[1].transport,
        McpTransport::Http(HttpTransport {
            url: "https://api.example.com/mcp".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer t0k".into())]),
        })
    );
    assert_eq!(got.notes.len(), 1, "{:?}", got.notes);
    assert!(got.notes[0].contains("local") && got.notes[0].contains("NOPE"));
}

#[tokio::test]
async fn no_file_or_a_file_without_servers_means_no_servers() {
    assert!(load(&MemFs::new()).await.unwrap().servers.is_empty());
    let fs = fs_with(json!({"other": 1}));
    assert!(load(&fs).await.unwrap().servers.is_empty());
}

#[tokio::test]
async fn broken_json_is_an_error_the_host_can_report() {
    let fs = MemFs::from_files([("/p/.mcp.json", "{not json")]);
    let Err(err) = load(&fs).await else {
        panic!("broken JSON was read");
    };
    assert!(matches!(err, McpConfigError::Parse { .. }));
    assert_causes_said_once(&err);
}

#[tokio::test]
async fn an_argv_that_is_not_all_strings_is_refused_naming_the_server() {
    let fs = fs_with(json!({"mcpServers": {"s": {"command": "x", "args": ["--port", 1]}}}));
    let err = load(&fs).await;
    assert!(matches!(err, Err(McpConfigError::Invalid { server, .. }) if server == "s"));
}
