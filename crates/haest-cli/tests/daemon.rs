//! Background sessions (`haest --bg`): a conversation in a process of its
//! own, reached over its control socket, until something stops it.

#![cfg(feature = "daemon")]

mod support;

use std::{
    io::{BufRead, BufReader},
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Reply,
    background::{Background, Peer, answered},
    bash,
    reaped::{Found, Reaped, ReapedAsync, kill_tree},
    stderr, teaches_anvil, ty,
};

/// `haest ctl <args>` run to its end.
fn ctl(home: &Home, dir: &ControlDir, args: &[&str]) -> Output {
    let flag = dir.flag();
    home.haest(&[&["ctl"], args, &[flag.as_str()]].concat(), &[])
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `--bg` returns at once with the id; the session runs on in its own
/// process, takes input and slash commands from another program, and
/// stops when asked, its session saved and its log kept.
#[test]
fn bg_runs_the_conversation_on_until_ctl_stops_it() {
    let home = Home::new("bg-run");
    let dir = ControlDir::new("bgrun");
    let model = FakeModel::new([
        Reply::Text("first answer".into()),
        Reply::Text("second answer".into()),
    ]);
    home.serve(&model);
    let (bg, out) = Background::start(&home, &dir, &["first question"]);
    assert!(stderr(&out).contains("haest attach"), "{}", stderr(&out));
    let mode = |p| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.0.join(format!("{}.sock", bg.sid))), 0o600);

    // Its first turn, the command line's prompt, runs without anyone there.
    let mut peer = Peer::connect(&dir, &bg.sid);
    peer.send(json!({"type": "events", "after": 0, "follow": true}));
    let seen = peer.until(|f| ty(f) == "status" && f["state"] == "idle" && f["messages"] == 2);
    assert!(answered(&seen, "first answer"), "{seen:#?}");

    let out = ctl(&home, &dir, &["list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(list[0]["background"], true, "{list}");
    assert_eq!(list[0]["access"], "command");

    // A slash command is resolved there, as at haest's own prompt: no
    // model call.
    let id = peer.send(json!({"type": "turn", "text": "/model"}));
    let seen = peer.until(|f| ty(f) == "reply" && f["id"] == id.as_str());
    let said = seen
        .iter()
        .any(|f| ty(f) == "notice" && f["text"] == "Model: local:m");
    assert!(said, "{seen:#?}");
    let out = ctl(&home, &dir, &["send", bg.id(), "second question"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        model.requests().len(),
        2,
        "the slash command reached the model"
    );

    let out = ctl(&home, &dir, &["stop", bg.id()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(bg.ends(), "the background session did not end");
    assert!(dir.is_empty(), "its socket and discovery file are gone");
    assert_eq!(home.sessions().len(), 1, "its session is saved");

    let out = ctl(&home, &dir, &["logs", bg.id()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let log = stdout(&out);
    assert!(
        log.contains("first answer") && log.contains("second answer"),
        "{log}"
    );
}

/// The sandbox keeps its edits in memory, where nothing attached could
/// apply them: `--bg` refuses it before it starts anything.
#[test]
fn bg_refuses_the_sandbox() {
    let home = Home::new("bg-sandbox");
    let dir = ControlDir::new("bgsand");
    let flag = dir.flag();
    let out = home.haest(&["--bg", "-m", "local:m", flag.as_str(), "x"], &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("real workspace"), "{}", stderr(&out));
    assert!(dir.is_empty());
}

/// An approval asked with nobody attached waits (no terminal could deny
/// it), every program attached sees it, and the first answer counts.
#[test]
fn an_approval_waits_for_whoever_attaches_and_the_first_answer_counts() {
    let home = Home::new("bg-approve");
    let dir = ControlDir::new("bgappr");
    let model = FakeModel::new([bash("rm -rf build"), Reply::Text("cleaned".into())]);
    home.serve(&model);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let args = ["--tools", "bash", "--approvals", "clean up"];
    let (bg, _) = Background::start(&home, &dir, &args);

    // Asked before anyone attached: still open seconds later.
    std::thread::sleep(Duration::from_secs(2));
    let mut first = Peer::connect(&dir, &bg.sid);
    let mut second = Peer::connect(&dir, &bg.sid);
    for peer in [&mut first, &mut second] {
        peer.send(json!({"type": "events", "after": 0, "follow": true}));
    }
    let ask = first.until(|f| ty(f) == "approval_ask").pop().unwrap();
    let seen = second.until(|f| ty(f) == "approval_ask");
    assert!(
        !seen.iter().any(|f| ty(f) == "approval_answered"),
        "{seen:#?}"
    );

    let id = first.send(json!({"type": "approval_answer", "ask": ask["ask"], "answer": "allow"}));
    assert_eq!(first.reply(&id)["ok"], true);
    let late = second.send(json!({"type": "approval_answer", "ask": ask["ask"], "answer": "deny"}));
    let seen =
        second.until(|f| ty(f) == "assistant" && f["message"]["content"][0]["text"] == "cleaned");
    let answered_by = seen.iter().find(|f| ty(f) == "approval_answered").unwrap();
    assert_eq!(answered_by["answer"], "allow", "{answered_by}");
    // Its reply may come before the answer or after it.
    let is_late = |f: &serde_json::Value| ty(f) == "reply" && f["id"] == late.as_str();
    let refused = match seen.iter().find(|f| is_late(f)) {
        Some(reply) => reply.clone(),
        None => second.reply(&late),
    };
    assert_eq!(refused["ok"], false, "a late answer is refused: {refused}");
    assert!(!home.0.join("w/build").exists(), "the allowed command ran");

    let out = ctl(&home, &dir, &["stop", bg.id()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(bg.ends());
}

/// A background session teaches the model the ANVIL kinds `anvil` names
/// only when something answers a block there: a broker link that may
/// answer asks (`broker_access = command`). `haest attach` draws the
/// blocks and asks none, so with no link, or one that may only watch, the
/// model is taught none and the inventory names none. The link is
/// configured and never dialed: with no `HAEST_BROKER_TOKEN` the run goes
/// on without it, and what was decided does not change.
#[test]
fn a_background_session_teaches_anvil_only_with_a_link_that_answers() {
    let url = "ws://127.0.0.1:9/agents";
    let cases = [
        ("none", &[][..], false),
        (
            "watch",
            &["--broker-url", url, "--broker-access", "watch"][..],
            false,
        ),
        (
            "command",
            &["--broker-url", url, "--broker-access", "command"][..],
            true,
        ),
    ];
    for (name, link, taught) in cases {
        let home = Home::new(&format!("bg-anvil-{name}"));
        let dir = ControlDir::new(&format!("bganvil-{name}"));
        let model = FakeModel::new([Reply::Text("deployed".into())]);
        home.serve(&model);
        let args = [&["--anvil", "choice"][..], link, &["deploy"]].concat();
        let (bg, _) = Background::start(&home, &dir, &args);
        let mut peer = Peer::connect(&dir, &bg.sid);
        peer.send(json!({"type": "events", "after": 0, "follow": true}));
        let seen = peer.until(|f| ty(f) == "status" && f["state"] == "idle" && f["messages"] == 2);
        assert!(answered(&seen, "deployed"), "{name}: {seen:#?}");

        let sent = model.requests();
        assert_eq!(teaches_anvil(&sent[0]), taught, "{name}");
        let id = peer.send(json!({"type": "inventory"}));
        let offered = &peer.reply(&id)["result"];
        let kinds = if taught {
            json!(["choice"])
        } else {
            Value::Null
        };
        assert_eq!(offered["anvil"], kinds, "{name}: {offered}");

        let out = ctl(&home, &dir, &["stop", bg.id()]);
        assert!(out.status.success(), "{name}: {}", stderr(&out));
        assert!(bg.ends(), "{name}: the background session did not end");
    }
}

/// A resume of a session that already runs in the background starts no
/// second one: `--bg` names the one running.
#[test]
fn bg_resume_of_a_session_running_in_the_background_starts_nothing() {
    let home = Home::new("bg-resume");
    let dir = ControlDir::new("bgres");
    let model = FakeModel::new([Reply::Text("hi".into())]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["hello"]);
    let mut peer = Peer::connect(&dir, &bg.sid);
    let id = peer.send(json!({"type": "snapshot"}));
    let session = peer.reply(&id)["result"]["session"]
        .as_str()
        .unwrap()
        .to_string();

    let flag = dir.flag();
    let args = [
        "--bg",
        "-m",
        "local:m",
        "-w",
        "real",
        "--resume",
        &session,
        flag.as_str(),
    ];
    let out = home.haest(&args, &[LOCAL_KEY]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), bg.id());
    assert!(stderr(&out).contains("already runs"), "{}", stderr(&out));
    let out = ctl(&home, &dir, &["list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");
}

/// SIGTERM ends a background session as `stop` does: its session saved,
/// its files gone; SIGHUP, which no terminal sends it, changes nothing.
#[test]
fn sigterm_stops_a_background_session_and_sighup_does_not() {
    let home = Home::new("bg-term");
    let dir = ControlDir::new("bgterm");
    let model = FakeModel::new([Reply::Text("hi".into())]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &[]);
    // The process its discovery file names, which runs now; signalled only
    // while it is still that process.
    let file = dir.0.join(format!("{}.json", bg.sid));
    let d: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let pid = i32::try_from(d["pid"].as_i64().unwrap()).unwrap();
    let session = Found::read(pid).expect("the session's process runs");
    assert!(session.signal(libc::SIGHUP), "SIGHUP not sent");
    std::thread::sleep(Duration::from_millis(500));
    assert!(bg.runs(), "SIGHUP stopped it");
    // Its log, followed until it ends.
    let flag = dir.flag();
    let follow = Reaped(
        home.command(&["ctl", "logs", bg.id(), "--follow", flag.as_str()])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(session.signal(libc::SIGTERM), "SIGTERM not sent");
    assert!(bg.ends(), "SIGTERM did not stop it");
    assert!(dir.is_empty());
    let followed = follow.wait_with_output().unwrap();
    assert!(followed.status.success());
    assert!(
        stdout(&followed).contains("SIGTERM"),
        "{}",
        stdout(&followed)
    );
    let out = ctl(&home, &dir, &["logs", bg.id()]);
    assert!(stdout(&out).contains("SIGTERM"), "{}", stdout(&out));
}

/// A background session's pid is no child of the test's, so the system
/// may give it to another process once the session ends: the helpers that
/// kill one check, before each signal, that `ps` still says the parent and
/// start time it said as the process was found. A pid whose start time or
/// parent changed is another process's, and gets nothing.
#[test]
fn a_pid_given_to_another_process_gets_no_signal() {
    let mut sleep = Reaped(Command::new("sleep").arg("30").spawn().unwrap());
    let found = Found::read(i32::try_from(sleep.id()).unwrap()).expect("ps sees the sleep");
    assert_eq!(found.ppid, i32::try_from(std::process::id()).unwrap());
    let started_again = Found {
        started: "Thu Jan  1 00:00:00 1970".into(),
        ..found.clone()
    };
    assert!(
        !started_again.signal(libc::SIGKILL),
        "a new start time was signalled"
    );
    // init: the parent of a process whose own parent ended.
    let orphaned = Found {
        ppid: 1,
        ..found.clone()
    };
    assert!(
        !orphaned.signal(libc::SIGKILL),
        "a new parent was signalled"
    );
    assert!(sleep.try_wait().unwrap().is_none(), "the sleep was killed");
    assert!(
        found.signal(libc::SIGKILL),
        "the sleep itself was not signalled"
    );
    assert_eq!(sleep.wait().unwrap().signal(), Some(libc::SIGKILL));
}

/// The tree under a process is killed to its last grandchild: each child
/// before its parent, which would otherwise leave it init's, no longer
/// the parent it was found with, and never killed.
#[test]
fn a_tree_is_killed_to_its_last_grandchild() {
    let mut shell = Reaped(
        Command::new("sh")
            .args(["-c", "sleep 30 & echo $!; wait"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(shell.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let grandchild = Found::read(line.trim().parse().unwrap()).expect("ps sees the sleep");
    let root = Found::read(i32::try_from(shell.id()).unwrap()).expect("ps sees the shell");
    assert_eq!(grandchild.ppid, root.pid);
    kill_tree(root);
    assert_eq!(shell.wait().unwrap().signal(), Some(libc::SIGKILL));
    // Gone, or its pid another process's: no sleep of this start runs.
    let deadline = Instant::now() + Duration::from_secs(5);
    let gone = || Found::read(grandchild.pid).is_none_or(|now| now.started != grandchild.started);
    while !gone() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        gone(),
        "the grandchild runs on: {:?}",
        Found::read(grandchild.pid)
    );
}

/// A child tokio spawned, held in `ReapedAsync`, is killed to its last
/// grandchild when it drops (as acp.rs's `haest acp` and the Bash it runs);
/// `kill_on_drop` alone kills only the child.
#[tokio::test]
async fn an_async_child_is_killed_to_its_last_grandchild() {
    use tokio::io::{AsyncBufReadExt, BufReader as AsyncReader};

    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", "sleep 30 & echo $!; wait"])
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    let mut shell = ReapedAsync(cmd.spawn().unwrap());
    let mut line = String::new();
    AsyncReader::new(shell.stdout.take().unwrap())
        .read_line(&mut line)
        .await
        .unwrap();
    let grandchild = Found::read(line.trim().parse().unwrap()).expect("ps sees the sleep");
    drop(shell);
    let deadline = Instant::now() + Duration::from_secs(5);
    let gone = || Found::read(grandchild.pid).is_none_or(|now| now.started != grandchild.started);
    while !gone() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        gone(),
        "the grandchild runs on: {:?}",
        Found::read(grandchild.pid)
    );
}
