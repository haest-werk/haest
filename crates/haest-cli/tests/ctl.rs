//! `haest ctl` against a haest running with its control socket on, as a
//! second terminal meets it.

mod support;

use std::{
    io::{BufRead, BufReader, Write},
    os::{fd::OwnedFd, unix::fs::PermissionsExt, unix::net::UnixStream},
    path::Path,
    process::Stdio,
    time::Duration,
};

use haest::core::remedy::Limit;
use serde_json::{Value, json};
use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Parent, Reply, bash, ctl, pty::Pty, reaped::Reaped,
    stderr, stdout, ty,
};

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn ctl_events_follow_shows_a_live_turn_until_the_run_ends() {
    let home = Home::new("ctl-follow");
    let dir = ControlDir::new("follow");
    let model = FakeModel::new([bash("sleep 2"), Reply::Text("all done".into())]);
    home.serve(&model);

    // A run in print mode, its turn kept going by a tool that sleeps.
    let flag = dir.flag();
    let args = [
        "-p",
        "go",
        "-m",
        "local:m",
        "--workspace",
        "real",
        "--tools",
        "bash",
        "--control-socket",
        "watch",
        flag.as_str(),
    ];
    let run = Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let sid = dir.sid();
    assert_eq!(mode(&dir.0), 0o700);
    assert_eq!(mode(&dir.0.join(format!("{sid}.sock"))), 0o600);

    // A second terminal follows it, by a prefix of its id.
    let flag = dir.flag();
    let mut watch = Reaped(
        home.command(&[
            "ctl",
            "events",
            &sid[..8],
            "--follow",
            "--json",
            flag.as_str(),
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap(),
    );
    let lines = BufReader::new(watch.stdout.take().unwrap());
    let frames: Vec<Value> = lines
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    // The watcher's stream ended with the run.
    assert!(watch.wait().unwrap().success());
    let run = run.wait_with_output().unwrap();
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert_eq!(stdout(&run), "all done\n");

    let types: Vec<&str> = frames.iter().map(ty).collect();
    assert!(types.contains(&"tool_result"), "{types:?}");
    let said = frames.iter().rfind(|f| ty(f) == "assistant").unwrap();
    assert_eq!(said["message"]["content"][0]["text"], "all done");
    assert!(
        frames.iter().all(|f| f["sid"] == sid.as_str()),
        "one stream"
    );
    assert!(
        !types.contains(&"hello") && !types.contains(&"reply"),
        "the connection's own frames are not shown"
    );
    assert!(dir.is_empty(), "the socket and its discovery file are gone");
}

/// `haest ctl events` at a terminal draws in the `theme` setting's colors,
/// as the conversation's own terminal does: here Dracula's accent on the
/// answer's inline code, 24-bit where `COLORTERM` says so.
#[test]
fn ctl_events_at_a_terminal_draws_in_the_theme() {
    const DRACULA_ACCENT: &str = "38;2;107;229;253";
    let home = Home::new("ctl-theme");
    let dir = ControlDir::new("theme");
    let model = FakeModel::new([bash("sleep 2"), Reply::Text("all `done`".into())]);
    home.serve(&model);
    let flag = dir.flag();
    let args = [
        "-p",
        "go",
        "-m",
        "local:m",
        "--workspace",
        "real",
        "--tools",
        "bash",
        "--control-socket",
        "watch",
        flag.as_str(),
    ];
    let run = Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let sid = dir.sid();

    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut watch = Reaped(
        home.command(&["ctl", "events", &sid[..8], "--follow", flag.as_str()])
            .env("HAEST_THEME", "dracula")
            .env("COLORTERM", "truecolor")
            .stdin(Stdio::null())
            .stdout(tty())
            .stderr(tty())
            .spawn()
            .unwrap(),
    );
    drop(end);
    let ended = watch.exits(Duration::from_secs(30));
    let run = run.wait_with_output().unwrap();
    let screen = pty.hang_up();
    assert!(ended, "{screen:?}");
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));
    assert!(screen.contains("done"), "{screen:?}");
    assert!(screen.contains(DRACULA_ACCENT), "{screen:?}");
}

#[test]
fn a_command_socket_takes_input_and_an_interrupt_and_a_watch_one_refuses_them() {
    let home = Home::new("ctl-drive");
    let dir = ControlDir::new("drive");
    let model = FakeModel::new([Reply::Text("hello, other program".into()), bash("sleep 30")]);
    home.serve(&model);
    let flag = dir.flag();
    let mut host = Parent::start(
        &home,
        &[
            "--workspace",
            "real",
            "--tools",
            "bash",
            "--control-socket",
            "command",
            flag.as_str(),
        ],
    );
    let sid = dir.sid();

    // list and inspect see it.
    let out = ctl(&home, &dir, &["list", "--json"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let list: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(list[0]["sid"], sid.as_str());
    assert_eq!(list[0]["access"], "command");
    assert_eq!(list[0]["model"], "local:m");
    let out = ctl(&home, &dir, &["inspect", &sid, "--json"]);
    let now: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(
        (now["state"].as_str(), now["messages"].as_u64()),
        (Some("idle"), Some(0))
    );

    // send: a turn of its own, waited for.
    let out = ctl(&home, &dir, &["send", &sid, "hi", "there"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("The turn ended (end_turn)"),
        "{}",
        stderr(&out)
    );
    let sent = model.requests();
    let last = &sent[0]["messages"].as_array().unwrap().last().unwrap()["content"];
    assert!(last.to_string().contains("hi there"), "{last}");
    // The host's parent saw that turn in the stream.
    host.until(|f| {
        ty(f) == "assistant" && f["message"]["content"][0]["text"] == "hello, other program"
    });

    // interrupt: the parent's running turn stops.
    host.turn("t1", "sleep");
    host.until(|f| ty(f) == "assistant");
    std::thread::sleep(Duration::from_millis(300));
    let out = ctl(&home, &dir, &["interrupt", &sid[..6]]);
    assert!(out.status.success(), "{}", stderr(&out));
    let frames = host.reply("t1");
    assert_eq!(
        frames.last().unwrap()["result"]["stopReason"],
        "aborted",
        "{frames:#?}"
    );

    let (code, err) = host.finish();
    assert_eq!(code, Some(0), "{err}");
    assert!(dir.is_empty());
    let out = ctl(&home, &dir, &["list"]);
    assert!(
        stderr(&out).contains("No haest with a control socket"),
        "{}",
        stderr(&out)
    );
}

/// `haest ctl send` to a haest with a command socket and `flags`, its model
/// answering `script`: what `ctl send` said, the turn's end as the host's
/// own stream carried it, and how many model calls were made.
fn ctl_send_with(
    name: &str,
    flags: &[&str],
    script: impl IntoIterator<Item = Reply>,
) -> (String, Value, usize) {
    let home = Home::new(&format!("ctl-{name}"));
    let dir = ControlDir::new(name);
    let model = FakeModel::new(script);
    home.serve(&model);
    let flag = dir.flag();
    let socket = ["--tools", "bash", "--control-socket", "command", &flag];
    let host = Parent::start(&home, &[&socket[..], flags].concat());
    let sid = dir.sid();

    let out = ctl(&home, &dir, &["send", &sid, "run true"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let ended = host.until(|f| ty(f) == "turn_end").pop().unwrap();
    let calls = model.requests().len();
    let (code, err) = host.finish();
    assert_eq!(code, Some(0), "{err}");
    (stderr(&out), ended, calls)
}

/// A turn a turn cap stopped ends `max_tokens`, as one the model's own
/// output limit cut does: `haest ctl send` shows haest's stop text as it
/// is, then how to go on, as the `haest` command does, and never that stop
/// reason.
#[test]
fn ctl_send_shows_a_turn_caps_stop_text_then_how_to_go_on() {
    let script = [bash("true"), Reply::Text("never".into())];
    let (said, ended, calls) = ctl_send_with("cap", &["--max-turn-steps", "1"], script);
    let stop_text = ended["error"].as_str().expect("the turn's stop text");
    let hint = Limit::TurnSteps(1).next_turn_hint().expect("a turn cap's");
    assert_eq!(said.lines().collect::<Vec<_>>(), [stop_text, hint]);
    assert!(!said.contains("max_tokens"), "{said}");
    assert_eq!(calls, 1, "a call past the cap");
}

/// A request too big ends its turn `error`, as a failed model call does:
/// `haest ctl send` says the turn ended, naming the cap, and what failed.
#[test]
fn ctl_send_names_the_cap_of_a_turn_a_request_too_big_ended() {
    let script = [Reply::Text("never".into())];
    let (said, ended, calls) = ctl_send_with("reqcap", &["--max-request-tokens", "10"], script);
    let failed = ended["error"].as_str().expect("what failed");
    let cap = Limit::RequestTokens(10).stop_label().expect("a cap's");
    assert!(said.contains(&cap) && said.contains(failed), "{said}");
    assert_eq!(calls, 0, "the request was sent");
}

#[test]
fn a_watch_socket_refuses_send_and_an_unknown_id_says_where_to_look() {
    let home = Home::new("ctl-watch");
    let dir = ControlDir::new("watch");
    let model = FakeModel::new([]);
    home.serve(&model);
    let flag = dir.flag();
    let mut host = Parent::start(&home, &["--control-socket", "watch", flag.as_str()]);
    let sid = dir.sid();
    // The host said it opened, and how to follow it.
    let open = host.until(|f| {
        ty(f) == "notice"
            && f["text"]
                .as_str()
                .unwrap()
                .starts_with("Control socket open")
    });
    assert!(
        open.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains(&sid[..8])
    );

    let out = ctl(&home, &dir, &["send", &sid, "hi"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("may only watch"), "{}", stderr(&out));
    assert!(model.requests().is_empty(), "no turn ran");
    let out = ctl(&home, &dir, &["interrupt", &sid]);
    assert_eq!(out.status.code(), Some(1));

    let out = ctl(&home, &dir, &["inspect", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("haest ctl list lists them"),
        "{}",
        stderr(&out)
    );

    host.send(json!({"v": 1, "id": "x", "type": "control", "verb": "close"}));
    let (code, err) = host.finish();
    assert_eq!(code, Some(0), "{err}");
}

/// A peer on the session's socket sends `close`: the connection, to read
/// its reply from.
fn send_close(dir: &ControlDir, sid: &str) -> UnixStream {
    let socket = dir.0.join(format!("{sid}.sock"));
    let mut peer = UnixStream::connect(socket).unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let close = json!({"v": 1, "id": "c1", "type": "control", "verb": "close"});
    writeln!(peer, "{close}").unwrap();
    peer
}

/// A peer on the session's socket sends `close`, and waits for its reply:
/// true when the reply came, ok.
fn peer_closes(dir: &ControlDir, sid: &str) -> bool {
    BufReader::new(send_close(dir, sid))
        .lines()
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
        .find(|f| ty(f) == "reply" && f["id"] == "c1")
        .is_some_and(|reply| reply["ok"] == true)
}

/// `haest <args>` at a terminal (`pty_end` its stdin, stdout and stderr),
/// with a command socket in `dir`, in the default sandbox; killed and
/// reaped when dropped.
fn at_a_prompt(home: &Home, dir: &ControlDir, args: &[&str], pty_end: &OwnedFd) -> Reaped {
    let flag = dir.flag();
    let socket = ["--control-socket", "command", flag.as_str()];
    let on_the_terminal = || Stdio::from(pty_end.try_clone().unwrap());
    Reaped(
        home.command(&[&["-m", "local:m", "--tools", "bash"], &socket[..], args].concat())
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on_the_terminal())
            .stdout(on_the_terminal())
            .stderr(on_the_terminal())
            .spawn()
            .unwrap(),
    )
}

/// How long a haest at a prompt has to exit once it is told to.
const EXIT_WAIT: Duration = Duration::from_secs(20);

/// What the screen `s` showed from byte `at` on (at a character boundary).
fn since(s: &str, at: usize) -> &str {
    let at = (at..=s.len())
        .find(|&i| s.is_char_boundary(i))
        .unwrap_or(s.len());
    &s[at..]
}

/// A peer closes a `-p` run while its turn runs, after the model wrote a
/// file in the sandbox: the run still names the file it drops, as every
/// `-p` run that ends with sandbox edits does.
#[test]
fn a_peers_close_of_a_print_run_names_what_the_sandbox_drops() {
    let home = Home::new("ctl-close-print");
    let dir = ControlDir::new("closep");
    let model = FakeModel::new([
        bash("echo sandboxed > new.txt"),
        bash("sleep 30"),
        Reply::Text("done".into()),
    ]);
    home.serve(&model);
    let flag = dir.flag();
    let args = [
        "-p",
        "write new.txt",
        "--json",
        "-m",
        "local:m",
        "--tools",
        "bash",
        "--control-socket",
        "command",
        flag.as_str(),
    ];
    let run = Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let sid = dir.sid();
    // The model was asked again: new.txt is written and the sleep runs.
    for _ in 0..300 {
        if model.requests().len() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    // Its reply may not come: the run exits as the conversation ends.
    let _peer = send_close(&dir, &sid);

    let run = run.wait_with_output().unwrap();
    let frames: Vec<Value> = stdout(&run)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let named = frames.iter().any(|f| {
        ty(f) == "notice"
            && f["level"] == "warning"
            && f["text"].as_str().unwrap().contains("new.txt")
    });
    assert!(
        named,
        "no warning names new.txt: {frames:#?}\n{}",
        stderr(&run)
    );
    assert!(!home.0.join("w/new.txt").exists());
}

/// A peer closes the conversation while the human's prompt is open and the
/// sandbox holds a file the model wrote. The close is served as ever; the
/// terminal says at once, with no key pressed, that the conversation ended
/// and names the file, and the human can still /apply it before leaving.
#[test]
fn a_peers_close_at_the_prompt_leaves_the_sandbox_to_the_human() {
    let home = Home::new("ctl-close-sandbox");
    let dir = ControlDir::new("closesb");
    let model = FakeModel::new([
        bash("echo sandboxed > new.txt"),
        Reply::Text("wrote new.txt".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut child = at_a_prompt(&home, &dir, &["write new.txt"], &end);
    let prompt = |s: &str| {
        s.find("wrote new.txt")
            .is_some_and(|at| s[at..].contains("❯ "))
    };
    let ready = pty.wait_for(Duration::from_secs(30), prompt);
    assert!(ready, "no prompt after the turn:\n{}", pty.screen());
    // A margin for the line editor to finish drawing the prompt, so `before`
    // counts none of it.
    std::thread::sleep(Duration::from_millis(300));
    let before = pty.screen().len();

    assert!(peer_closes(&dir, &dir.sid()), "the close was not served");
    let said = pty.wait_for(Duration::from_secs(10), |s| {
        since(s, before).contains("new.txt")
    });
    assert!(
        said,
        "the terminal did not name new.txt after the close:\n{}",
        since(&pty.screen(), before)
    );

    pty.type_keys("/apply\n");
    let file = home.0.join("w/new.txt");
    for _ in 0..100 {
        if file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let applied = std::fs::read_to_string(&file).ok();
    pty.type_keys("\x04");
    let left = child.exits(EXIT_WAIT);
    let _ = child.kill();
    assert_eq!(
        applied.as_deref(),
        Some("sandboxed\n"),
        "/apply after the close did not write new.txt:\n{}",
        pty.screen()
    );
    assert!(left, "haest did not exit on Ctrl+D:\n{}", pty.screen());
}

/// A peer closes a conversation with nothing in the sandbox: it ends at
/// once, as it always did, and the open prompt says so at once, not at the
/// next Enter; Enter then leaves.
#[test]
fn a_peers_close_with_nothing_to_lose_ends_the_prompt_at_once() {
    let home = Home::new("ctl-close-nothing");
    let dir = ControlDir::new("closeno");
    let model = FakeModel::new([Reply::Text("hello".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut child = at_a_prompt(&home, &dir, &["say hello"], &end);
    let prompt = |s: &str| s.find("hello").is_some_and(|at| s[at..].contains("❯ "));
    let ready = pty.wait_for(Duration::from_secs(30), prompt);
    assert!(ready, "no prompt after the turn:\n{}", pty.screen());
    std::thread::sleep(Duration::from_millis(300));
    let before = pty.screen().len();

    assert!(peer_closes(&dir, &dir.sid()), "the close was not served");
    let said = pty.wait_for(Duration::from_secs(10), |s| {
        since(s, before).to_lowercase().contains("ended")
    });
    assert!(
        said,
        "the prompt did not say the conversation ended:\n{}",
        since(&pty.screen(), before)
    );
    pty.type_keys("\n");
    let left = child.exits(EXIT_WAIT);
    let _ = child.kill();
    assert!(left, "haest did not exit on Enter:\n{}", pty.screen());
    assert!(dir.is_empty(), "the socket is gone");
}

#[test]
fn a_project_file_cannot_open_a_control_socket() {
    let home = Home::new("ctl-project");
    // Even a project you trust.
    let user = home.0.join(".config/haest");
    std::fs::create_dir_all(&user).unwrap();
    let w = std::fs::canonicalize(home.0.join("w")).unwrap();
    std::fs::write(
        user.join("config.toml"),
        format!("trusted_dirs = [{:?}]\n", w.display().to_string()),
    )
    .unwrap();
    let project = home.0.join("w/.haest");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("config.toml"),
        "control_socket = \"command\"\n",
    )
    .unwrap();
    let out = home.haest(&["settings"], &[]);
    assert_ne!(out.status.code(), Some(0), "{}", stdout(&out));
    assert!(stderr(&out).contains("control_socket"), "{}", stderr(&out));
}

/// A `--data-dir` too deep for a socket's path (141 bytes here; a socket
/// address has room for about 100): the control socket is served all the
/// same, and `haest ctl` given the same dir finds and reaches it.
#[test]
fn a_data_dir_too_deep_for_a_socket_path_still_serves_its_control_socket() {
    let home = Home::new("ctl-deep");
    let model = FakeModel::new([Reply::Text("hi".into())]);
    home.serve(&model);
    let mut deep = home.0.join("data");
    while deep.as_os_str().len() < 141 {
        let room = 141 - deep.as_os_str().len() - 1;
        deep.push("d".repeat(room.min(60)));
    }
    assert_eq!(deep.as_os_str().len(), 141);
    let flag = format!("--data-dir={}", deep.display());
    let parent = Parent::start(&home, &["--control-socket", "command", flag.as_str()]);
    let control = deep.join("control");
    let mut listed = None;
    for _ in 0..250 {
        let out = home.haest(&["ctl", "list", "--json", flag.as_str()], &[]);
        let list: Value = serde_json::from_str(&stdout(&out)).unwrap_or(Value::Null);
        if list.as_array().is_some_and(|l| !l.is_empty()) {
            listed = Some(list);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let list = listed.unwrap_or_else(|| panic!("nothing listed in {}", control.display()));
    let sid = list[0]["sid"].as_str().unwrap().to_string();
    let out = home.haest(&["ctl", "inspect", &sid, "--json", flag.as_str()], &[]);
    assert!(out.status.success(), "{}", stderr(&out));
    let (code, err) = parent.finish();
    assert_eq!(code, Some(0), "{err}");
}
