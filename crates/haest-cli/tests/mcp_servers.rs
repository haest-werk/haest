//! The MCP servers haest starts: the Ctrl+C a human types to stop a turn
//! never reaches them, and the signals that end haest end them too.

mod support;

use std::{
    fs::File,
    process::Stdio,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use support::{
    FakeModel, Home, LOCAL_KEY, Reply, bash,
    mcp::{McpServer, OnEof, PID_TOOL},
    pty::Pty,
    reaped::{Reaped, Watched, tool_running},
    session::in_the_foreground,
};

/// What the last tool result in `request` (a chat completions body) says.
fn last_tool_result(request: &Value) -> String {
    let messages = request["messages"].as_array().cloned().unwrap_or_default();
    let result = messages.iter().rev().find(|m| m["role"] == "tool");
    let content = result.map(|m| m["content"].clone()).unwrap_or_default();
    match content {
        Value::String(text) => text,
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    }
}

/// Ctrl+C while a turn runs stops the turn: in line mode the terminal
/// sends it as SIGINT to its foreground process group, haest's. The MCP
/// server haest started does not get it, so it still answers in the next
/// turn (a server that ends on SIGINT, as most do, would be gone).
#[test]
fn ctrl_c_mid_turn_never_reaches_the_mcp_server() {
    let home = Home::new("mcp-ctrl-c");
    let model = FakeModel::new([
        bash("sleep 20"),
        Reply::Tool(PID_TOOL.into(), json!({})),
        Reply::Text("the server answered".into()),
    ]);
    home.serve(&model);
    let server = McpServer::new(&home, OnEof::Ends);
    let (mut pty, end) = Pty::open();
    let on = || Stdio::from(end.try_clone().unwrap());
    let flag = server.flag();
    let args = ["-w", "real", "--approvals=false", "--tools", "bash"];
    let mut command = home.command(&[&args[..], &[&flag, "-m", "local:m"]].concat());
    command
        .env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(on())
        .stdout(on())
        .stderr(on());
    in_the_foreground(&mut command);
    let mut haest = Reaped(command.spawn().unwrap());
    let mcp = Watched(server.process());

    let prompt = pty.at_prompt(0, Duration::from_secs(30), "wait a while\r");
    assert!(prompt, "no prompt:\n{:?}", pty.screen());
    let _sleep = tool_running(&haest, "sleep 20");
    let since = pty.screen().len();
    pty.type_keys("\x03");
    let stopped = pty.at_prompt(since, Duration::from_secs(15), "ask the server\r");
    assert!(stopped, "the turn was not stopped:\n{:?}", pty.screen());
    let answered = pty.wait_for(Duration::from_secs(30), |s| {
        s[since..].contains("the server answered")
    });
    assert!(answered, "no answer:\n{:?}", pty.screen());

    // (the signals the server got, what its tool answered)
    let asked = model.requests();
    assert_eq!(
        (server.signals(), last_tool_result(&asked[2])),
        (String::new(), mcp.0.pid.to_string()),
        "the turn's Ctrl+C reached the MCP server"
    );
    pty.type_keys("\x04");
    assert!(
        haest.exits(Duration::from_secs(20)),
        "haest runs on after Ctrl+D:\n{:?}",
        pty.screen()
    );
}

/// `sig` ends haest while its turn runs a tool, and the MCP server it
/// started runs on once its stdin closes (MCP asks a server to end then;
/// not every one does). The signal reaches haest alone, so haest ends the
/// server on its way out: it is gone within the second haest gives what it
/// puts back before a signal's end, and a margin. Even a server that cannot
/// run then is, stopped here as a loaded machine can starve one: SIGTERM
/// first, then SIGKILL a quarter second on (`end_children`, whose test
/// checks that order). A server that never ran in that quarter second
/// cannot say it got the SIGTERM, so this test does not ask it: under load
/// one said nothing though haest had sent it 244 ms before the SIGKILL.
fn ending_haest_ends_its_mcp_server(name: &str, sig: i32) {
    let home = Home::new(name);
    let model = FakeModel::new([bash("sleep 300"), Reply::Text("slept".into())]);
    home.serve(&model);
    let server = McpServer::new(&home, OnEof::RunsOn);
    let flag = server.flag();
    let args = ["-w", "real", "--approvals=false", "--tools", "bash"];
    let print = [flag.as_str(), "-p", "sleep", "-m", "local:m"];
    let log = home.0.join("err.log");
    let mut haest = Reaped(
        home.command(&[&args[..], &print[..]].concat())
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::null())
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let mcp = Watched(server.process());
    let _sleep = tool_running(&haest, "sleep 300");
    assert!(mcp.0.signal(libc::SIGSTOP), "the server was not stopped");
    assert!(haest.signal(sig));
    let sent = Instant::now();
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        haest.exits(Duration::from_secs(10)),
        "haest still runs 10 s after signal {sig}:\n{}",
        said()
    );
    let within = sent + Duration::from_secs(3);
    while mcp.0.now().is_some() && Instant::now() < within {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        mcp.0.now(),
        None,
        "the MCP server outlived haest (signal {sig}):\n{}",
        said()
    );
    assert_eq!(server.signals(), "", "the stopped server ran");
}

#[test]
fn sigterm_ends_the_mcp_server_haest_started() {
    ending_haest_ends_its_mcp_server("mcp-term", libc::SIGTERM);
}

#[test]
fn sighup_ends_the_mcp_server_haest_started() {
    ending_haest_ends_its_mcp_server("mcp-hup", libc::SIGHUP);
}
