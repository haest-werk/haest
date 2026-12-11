//! `haest --stdio` driven the way a parent process drives it: request lines
//! on its stdin, frame lines on its stdout, against a model on a local socket.

mod support;

use std::{process::Child, time::Duration};

use serde_json::{Value, json};
use support::{FakeModel, Home, Parent, Reply, bash, reaped::tool_running, stderr, ty};

fn result(reply: &Value) -> &Value {
    assert_eq!(reply["ok"], true, "{reply}");
    &reply["result"]
}

#[test]
fn a_parent_drives_turns_stops_one_mid_tool_and_answers_every_ask() {
    let home = Home::new("stdio-drive");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = FakeModel::new([
        // t1: an answer.
        Reply::Text("hello".into()),
        // t2: a tool that runs until it is stopped.
        bash("sleep 30"),
        // t3: an ask allowed, one allowed always, the same again (no ask),
        // another denied.
        bash("rm -rf build"),
        bash("rm -rf build"),
        bash("rm -rf build"),
        bash("rm -rf dist"),
        Reply::Text("cleaned".into()),
        // t4: an ask the interrupt withdraws.
        bash("rm -rf out"),
    ]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &["--workspace", "real", "--tools", "bash"]);

    let hello = parent.until(|f| ty(f) == "hello").pop().unwrap();
    assert_eq!(hello["access"], "command");
    assert_eq!(hello["model"], "local:m");

    // Two turns, each replied at its end with how it ended.
    parent.turn("t1", "say hello");
    let frames = parent.reply("t1");
    assert_eq!(result(frames.last().unwrap())["stopReason"], "end_turn");
    let said = frames.iter().find(|f| ty(f) == "assistant").unwrap();
    assert_eq!(said["message"]["content"][0]["text"], "hello");

    parent.turn("t2", "wait a while");
    parent.until(|f| ty(f) == "assistant");
    // Stopped mid-tool: once its `sleep` runs.
    let _sleep = tool_running(&parent.child, "sleep 30");
    parent.control("i1", "interrupt");
    let frames = parent.reply("t2");
    assert_eq!(
        result(frames.last().unwrap())["stopReason"],
        "aborted",
        "{frames:#?}"
    );
    assert!(
        frames
            .iter()
            .any(|f| ty(f) == "reply" && f["id"] == "i1" && f["ok"] == true)
    );
    assert_eq!(model.requests().len(), 2, "no model call after the stop");

    // Asks: allow, always, the same call again with no ask, deny.
    parent.turn("t3", "clean up");
    let ask = parent.ask();
    assert_eq!(ask["toolName"], "Bash");
    assert_eq!(ask["key"], "rm -rf build");
    parent.answer("a1", &ask["ask"], "allow");
    assert_eq!(parent.reply("a1").last().unwrap()["ok"], true);

    let again = parent.ask();
    assert_ne!(again["ask"], ask["ask"], "an allow covers one call");
    parent.answer("a2", &again["ask"], "always");

    let frames = parent.until(|f| ty(f) == "approval_ask");
    let allowed = frames.iter().find(|f| ty(f) == "approval_auto");
    let allowed =
        allowed.unwrap_or_else(|| panic!("the third call ran on the always: {frames:#?}"));
    assert_eq!(
        (&allowed["toolName"], &allowed["key"]),
        (&json!("Bash"), &json!("rm -rf build")),
        "{allowed}"
    );
    let other = frames.last().unwrap();
    assert_eq!(
        other["key"], "rm -rf dist",
        "always covers only its own command"
    );
    parent.answer("a3", &other["ask"], "deny");

    let frames = parent.reply("t3");
    assert_eq!(result(frames.last().unwrap())["stopReason"], "end_turn");
    let denied = frames.iter().rfind(|f| ty(f) == "tool_result").unwrap();
    assert_eq!(denied["message"]["isError"], true, "{denied}");
    assert!(!home.0.join("w/build").exists(), "the allowed calls ran");

    // An ask the interrupt withdraws: an answer after it is refused.
    parent.turn("t4", "clean more");
    let ask = parent.ask();
    parent.control("i2", "interrupt");
    let frames = parent.reply("t4");
    assert_eq!(
        result(frames.last().unwrap())["stopReason"],
        "aborted",
        "{frames:#?}"
    );
    let withdrawn = frames
        .iter()
        .find(|f| ty(f) == "approval_withdrawn")
        .expect("withdrawn");
    assert_eq!(withdrawn["ask"], ask["ask"]);
    parent.answer("a4", &ask["ask"], "allow");
    let late = parent.reply("a4").pop().unwrap();
    assert_eq!(late["ok"], false, "{late}");

    // A request of another wire version is refused with its id.
    parent.send(json!({"v": 2, "id": "v2", "type": "turn", "text": "hi"}));
    let refused = parent.reply("v2").pop().unwrap();
    assert_eq!(refused["ok"], false);
    assert!(
        refused["error"].as_str().unwrap().contains("version"),
        "{refused}"
    );

    // Stdin closes: haest exits, its session saved.
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(home.sessions().len(), 1);
    assert_eq!(
        model.requests().len(),
        8,
        "every reply of the script was asked for"
    );
}

#[test]
fn a_close_ends_the_run_while_the_parent_still_holds_stdin() {
    let home = Home::new("stdio-close");
    let model = FakeModel::new([]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &[]);
    parent.until(|f| ty(f) == "hello");

    parent.control("x", "close");
    assert_eq!(parent.reply("x").last().unwrap()["ok"], true);
    // Stdin is still open: haest exits on its own.
    let status = wait(&mut parent.child, Duration::from_secs(10));
    assert_eq!(status, Some(0));
}

/// A run in the sandbox whose model writes `new.txt`, ended by `end` once
/// that turn is over: the parent is told, in a notice frame and on stderr,
/// that the file is only in the sandbox, which goes when haest exits: too
/// late for an `/apply`, so this is all the parent can learn of it.
fn a_sandbox_edit_is_named_when_the_run_ends(name: &str, end: impl FnOnce(&mut Parent)) {
    let home = Home::new(name);
    let model = FakeModel::new([
        bash("echo sandboxed > new.txt"),
        Reply::Text("wrote new.txt".into()),
    ]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &["--tools", "bash"]);
    parent.turn("t1", "write new.txt");
    let frames = parent.reply("t1");
    assert_eq!(result(frames.last().unwrap())["stopReason"], "end_turn");
    assert!(frames.iter().any(|f| ty(f) == "tool_result"), "{frames:#?}");

    end(&mut parent);
    let rest = parent.rest();
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");
    let named = rest.iter().find(|f| {
        ty(f) == "notice"
            && f["level"] == "warning"
            && f["text"].as_str().unwrap().contains("new.txt")
    });
    assert!(named.is_some(), "no notice names new.txt: {rest:#?}");
    assert!(err.contains("new.txt"), "stderr does not name it: {err}");
    assert!(
        !home.0.join("w/new.txt").exists(),
        "the sandbox wrote the disk"
    );
}

#[test]
fn stdin_closing_on_sandbox_edits_tells_the_parent_what_is_lost() {
    a_sandbox_edit_is_named_when_the_run_ends("stdio-lost-eof", Parent::close_stdin);
}

#[test]
fn a_close_on_sandbox_edits_tells_the_parent_what_is_lost() {
    a_sandbox_edit_is_named_when_the_run_ends("stdio-lost-close", |parent| {
        parent.control("x", "close");
    });
}

/// A turn's text that starts with `/` is a slash command, as at haest's own
/// prompt: answered in notice frames, no model call, and `/apply` puts the
/// sandbox's edits on disk while the conversation is open.
#[test]
fn a_parent_runs_slash_commands_as_turns() {
    let home = Home::new("stdio-slash");
    let model = FakeModel::new([
        bash("echo sandboxed > new.txt"),
        Reply::Text("wrote new.txt".into()),
        // /compact's summary.
        Reply::Text("Earlier: new.txt was written.".into()),
    ]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &["--tools", "bash"]);
    parent.turn("t1", "write new.txt");
    assert_eq!(
        result(parent.reply("t1").last().unwrap())["stopReason"],
        "end_turn"
    );

    parent.turn("s1", "/model");
    let frames = parent.reply("s1");
    let said = frames
        .iter()
        .any(|f| ty(f) == "notice" && f["text"] == "Model: local:m");
    assert!(said, "{frames:#?}");
    assert_eq!(
        model.requests().len(),
        2,
        "the slash command reached the model"
    );

    assert!(
        !home.0.join("w/new.txt").exists(),
        "the sandbox wrote the disk"
    );
    parent.turn("s2", "/apply");
    let frames = parent.reply("s2");
    assert_eq!(result(frames.last().unwrap())["stopReason"], "end_turn");
    let applied = std::fs::read_to_string(home.0.join("w/new.txt")).unwrap();
    assert_eq!(applied, "sandboxed\n", "{frames:#?}");
    assert_eq!(model.requests().len(), 2);

    // /compact runs the summary call: a `compacted` frame says so as it
    // happens, the human's, with the summary; the status counts it (it may
    // come just before the reply or after).
    parent.turn("s3", "/compact");
    let frames = parent.reply("s3");
    let compacted = frames.iter().find(|f| ty(f) == "compacted");
    let compacted = compacted.unwrap_or_else(|| panic!("no compacted frame: {frames:#?}"));
    assert_eq!(compacted["trigger"], "manual");
    assert_eq!(compacted["summary"], "Earlier: new.txt was written.");
    assert!(compacted["kept"].as_u64() > Some(0), "{compacted}");
    assert!(compacted["contextBefore"].as_u64() > Some(0), "{compacted}");
    assert!(compacted["contextAfter"].as_u64() > Some(0), "{compacted}");
    let counted = |f: &Value| ty(f) == "status" && f["compactions"] == 1;
    if !frames.iter().any(counted) {
        parent.until(counted);
    }
    assert_eq!(model.requests().len(), 3, "the summary call");
}

#[test]
fn stdio_takes_no_prompt() {
    let home = Home::new("stdio-prompt");
    let out = home.haest(&["--stdio", "do it"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("--stdio takes its requests on stdin"),
        "{}",
        stderr(&out)
    );
}

/// The child's exit code, once it has exited within `limit`.
fn wait(child: &mut Child, limit: Duration) -> Option<i32> {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("still running after {limit:?}");
}
