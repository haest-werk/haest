//! The first frame `haest attach` draws (PLAN D94): the conversation so
//! far, whatever the ring still keeps of it, and a turn that runs as the
//! terminal attaches, its open approval ask included.

use std::{
    io::{BufRead, BufReader, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use serde_json::Value;

use super::*;
use crate::support::first_user;

/// The frames a ring of `n` keeps: far fewer than a turn makes, so what
/// ran before the last turn is gone from it.
fn ring_of(home: &Home, n: usize) {
    let config = home.0.join(".config/haest/config.toml");
    std::fs::write(config, format!("event_ring = {n}\n")).unwrap();
}

/// How many times `text` shows on `pty`'s screen.
fn shown(pty: &Pty, text: &str) -> usize {
    without_styles(&pty.screen()).matches(text).count()
}

/// Waits for the background session `sid`'s next approval ask: its turn
/// runs, and waits on it.
fn asked(dir: &ControlDir, sid: &str) -> Peer {
    let mut peer = Peer::connect(dir, sid);
    peer.send(json!({"type": "events", "after": 0, "follow": true}));
    peer.until(|f| ty(f) == "approval_ask");
    peer
}

/// A conversation of three finished turns, one with a tool call, attached
/// after the fact while the ring keeps only the last few frames: every
/// turn shows, each once, the tool call as its block, and nothing says
/// any is missing (the first frame takes them from `history`).
#[test]
fn attach_draws_every_finished_turn_once_however_little_the_ring_keeps() {
    let home = Home::new("attach-first");
    let dir = ControlDir::new("atfirst");
    let model = FakeModel::new([
        Reply::Text("the first answer".into()),
        bash("echo listed"),
        Reply::Text("the second answer".into()),
        Reply::Text("the third answer".into()),
    ]);
    home.serve(&model);
    ring_of(&home, 3);
    let (bg, _) = Background::start(&home, &dir, &["--tools", "bash", "question one"]);
    let mut peer = Peer::connect(&dir, &bg.sid);
    for text in ["question two", "question three"] {
        let id = peer.send(json!({"type": "turn", "text": text}));
        peer.reply(&id);
    }
    idle_with(&dir, &bg.sid, 8);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "the third answer");
    let screen = without_styles(&pty.screen());
    for text in [
        "question one",
        "the first answer",
        "question two",
        "Bash(echo listed)",
        "the second answer",
        "question three",
        "the third answer",
    ] {
        assert_eq!(shown(&pty, text), 1, "{text:?}:\n{screen}");
    }
    let first = screen.find("the first answer").unwrap();
    let third = screen.find("the third answer").unwrap();
    assert!(first < third, "out of order:\n{screen}");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Attached while a turn waits on an approval, after a turn the ring no
/// longer keeps: the session gives no history while a turn runs, so the
/// terminal draws what the ring keeps without waiting for one. The
/// running turn shows whole and once, its ask is asked here, and `y`
/// answers it. Attached again once the turn ended, every turn shows.
#[test]
fn attached_while_an_approval_waits_the_ask_is_answered_here() {
    let home = Home::new("attach-midturn");
    let dir = ControlDir::new("atmid");
    let model = FakeModel::new([
        Reply::Text("the first answer".into()),
        bash("rm -rf build"),
        Reply::Text("cleaned".into()),
    ]);
    home.serve(&model);
    ring_of(&home, 3);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let args = ["--tools", "bash", "--approvals", "question one"];
    let (bg, _) = Background::start(&home, &dir, &args);
    idle_with(&dir, &bg.sid, 2);
    let mut peer = Peer::connect(&dir, &bg.sid);
    peer.send(json!({"type": "turn", "text": "clean up"}));
    let _waiting = asked(&dir, &bg.sid);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    question_after(&pty, 0);
    assert_eq!(shown(&pty, "clean up"), 1, "{}", pty.screen());
    pty.answer_once_read("y\n");
    prompt_after(&pty, "cleaned");
    assert!(
        !home.0.join("w/build").exists(),
        "the allowed call did not run"
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());

    idle_with(&dir, &bg.sid, 6);
    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "cleaned");
    for text in ["the first answer", "clean up", "cleaned"] {
        assert_eq!(shown(&pty, text), 1, "{text:?}:\n{}", pty.screen());
    }
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Attached while a command typed elsewhere holds the session (a
/// `/compact` whose summary waits until the test lets it go), between
/// turns: the session gives no history until it ends. The terminal draws
/// what the ring holds once it has waited a little, and the prompt is the
/// human's while the command still runs. The command ends, and the session
/// answers the history the first frame gave up on before the turn typed
/// next: once that turn's answer shows, nothing is drawn twice.
#[test]
fn attached_while_a_command_holds_the_session_the_prompt_opens_anyway() {
    let home = Home::new("attach-busy");
    let dir = ControlDir::new("atbusy");
    let summarize = Arc::new(AtomicBool::new(false));
    let go = summarize.clone();
    let mut calls = 0;
    let model = FakeModel::routed(move |_| {
        calls += 1;
        Some(Reply::Text(match calls {
            1 => "the first answer".into(),
            // /compact's summary, held well past the prompt's wait.
            2 => {
                let held = Instant::now();
                while !go.load(Ordering::SeqCst) && held.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                "the summary".into()
            }
            _ => "the second answer".into(),
        }))
    });
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["question one"]);
    idle_with(&dir, &bg.sid, 2);
    let mut peer = Peer::connect(&dir, &bg.sid);
    let compact = peer.send(json!({"type": "turn", "text": "/compact"}));
    let started = Instant::now();
    while model.requests().len() < 2 {
        assert!(started.elapsed() < EXIT_WAIT, "the summary was never asked");
        std::thread::sleep(Duration::from_millis(50));
    }

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    // The summary is held until the prompt opens: a terminal that waited
    // for the command never gets here.
    prompt_after(&pty, "Attached to");
    assert_eq!(shown(&pty, "the first answer"), 1, "{}", pty.screen());
    summarize.store(true, Ordering::SeqCst);
    peer.reply(&compact);
    pty.type_keys("question two\n");
    prompt_after(&pty, "the second answer");
    assert_eq!(shown(&pty, "the first answer"), 1, "{}", pty.screen());
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// An approval a subagent asks between turns, attached while the ring
/// keeps only its last few frames (none of main's messages): the ask is
/// asked here, and `y` answers it rather than going to the conversation
/// as a turn.
#[test]
fn a_subagents_ask_between_turns_is_answered_here() {
    let home = Home::new("attach-subask");
    let dir = ControlDir::new("atsub");
    let (mut main_calls, mut sub_calls) = (0, 0);
    let model = FakeModel::routed(move |body| {
        let bash = |id: &str, command: &str| {
            let input = json!({"command": command, "description": command});
            Reply::ToolWithId(id.into(), "Bash".into(), input)
        };
        if first_user(body).contains("SUBTASK") {
            sub_calls += 1;
            return Some(match sub_calls {
                // Needs no approval: main's turn ends meanwhile.
                1 => bash("sub-1", "sleep 3"),
                2 => bash("sub-2", "rm -rf build"),
                _ => Reply::Text("the subagent is done".into()),
            });
        }
        let task = json!({"description": "clean", "prompt": "SUBTASK: clean the build", "run_in_background": true});
        main_calls += 1;
        Some(match main_calls {
            1 => Reply::Tool("Agent".into(), task),
            // Main's turns: this one, and the one the subagent's answer
            // starts.
            _ => Reply::Text("noted".into()),
        })
    });
    home.serve(&model);
    ring_of(&home, 3);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let args = ["--tools", "bash", "--agents", "--approvals", "start it"];
    let (bg, _) = Background::start(&home, &dir, &args);
    let _waiting = asked(&dir, &bg.sid);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    question_after(&pty, 0);
    assert!(pty.screen().contains("rm -rf build"), "{}", pty.screen());
    pty.answer_once_read("y\n");
    let started = Instant::now();
    while home.0.join("w/build").exists() {
        let waited = started.elapsed() < EXIT_WAIT;
        assert!(
            waited,
            "the answer did not reach the ask:\n{}",
            pty.screen()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let typed = |m: &Value| m["role"] == "user" && m["content"] == "y";
    let sent = (model.requests().iter())
        .filter_map(|r| r["messages"].as_array().cloned())
        .any(|messages| messages.iter().any(typed));
    assert!(!sent, "y went to the conversation as input");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Attached while a turn runs, Ctrl+C stops it: the terminal knows from
/// its first frame that one runs. The turn waits on an approval, whose
/// question reads the terminal with its keys cooked, so Ctrl+C there is the
/// signal (attach in the terminal's foreground, as from a shell).
#[test]
fn attached_while_a_turn_runs_ctrl_c_stops_it() {
    let home = Home::new("attach-stop");
    let dir = ControlDir::new("atstop");
    let model = FakeModel::new([bash("rm -rf build")]);
    home.serve(&model);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let args = ["--tools", "bash", "--approvals", "clean up"];
    let (bg, _) = Background::start(&home, &dir, &args);
    let mut waiting = asked(&dir, &bg.sid);

    let (mut pty, end) = Pty::open();
    let attach = ["attach", bg.id()];
    let mut command = seated_command(&home, &dir, &attach, &end, Seat::Foreground);
    let mut child = Reaped(command.spawn().unwrap());
    question_after(&pty, 0);
    pty.answer_once_read("\x03");
    let ended = waiting.until(|f| ty(f) == "turn_end").pop().unwrap();
    assert_eq!(ended["stopReason"], "aborted", "{ended}");
    assert!(home.0.join("w/build").exists(), "the call ran");
    // The question is withdrawn with the turn: the prompt is back.
    prompt_after(&pty, "interrupted");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Keys typed before `haest attach`'s first frame is drawn wait for
/// that frame: the line they make is read below the history it was
/// typed against, never above it, and never echoed above it either
/// (T36). The stub session holds its events reply until the keys are
/// typed, so the wait is as long as the test needs: no race.
#[test]
fn keys_typed_at_attach_wait_for_the_first_frame() {
    let home = Home::new("attach-first-frame");
    let dir = ControlDir::new("atfirstframe");
    let stub = Stub::start(&dir, "stub-early");
    stub.open_snapshot();

    let (mut pty, end) = Pty::open();
    // NO_COLOR: the colour query at startup puts the terminal raw for a
    // moment, which is not the hold this test times.
    let mut command = terminal_command(&home, &dir, &["attach", stub.sid.as_str()], &end);
    command.env("NO_COLOR", "1");
    let mut child = Reaped(command.spawn().unwrap());
    assert!(
        echo_held_off(&end),
        "ECHO was never held off before the first frame:\n{}",
        pty.screen()
    );
    pty.type_keys("marker line\n");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !pty.screen().contains("marker line"),
        "the line was echoed or read before the first frame:\n{}",
        pty.screen()
    );
    stub.open_events();
    prompt_after(&pty, "the earlier answer");
    let screen = without_styles(&pty.screen());
    let earlier = screen.find("the earlier answer").unwrap();
    let marker = screen.find("marker line").unwrap();
    assert!(
        earlier < marker,
        "the line typed at attach did not wait for the first frame:\n{screen}"
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Ctrl+C while `haest attach` still waits for the session's snapshot:
/// the signal is taken by haest's own watch (queued for the prompt's
/// handler, where it asks nothing: no turn runs), never the terminal's
/// default kill, so attach goes on and its exit leaves ECHO as it
/// found it (T36 review round 3, M1).
#[test]
fn ctrl_c_while_attach_waits_for_the_snapshot_neither_kills_it_nor_leaves_echo_off() {
    let home = Home::new("attach-sigint");
    let dir = ControlDir::new("atsigint");
    let stub = Stub::start(&dir, "stub-sigint");

    let (mut pty, end) = Pty::open();
    let mut command = terminal_command(&home, &dir, &["attach", stub.sid.as_str()], &end);
    command.env("NO_COLOR", "1");
    let mut child = Reaped(command.spawn().unwrap());
    assert!(
        echo_held_off(&end),
        "ECHO was never held off at attach's start:\n{}",
        pty.screen()
    );
    interrupt(child.0.id());
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "Ctrl+C killed attach while it waited for the snapshot:\n{}",
        pty.screen()
    );
    stub.open_snapshot();
    stub.open_events();
    prompt_after(&pty, "the earlier answer");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
    assert!(echo(&end), "ECHO was left off:\n{}", pty.screen());
}

/// A control socket answering `haest attach` on the test's say-so:
/// hello at once, the snapshot and events replies when their gate
/// opens, anything else (inventory, a typed turn) at once. Its
/// history is one finished exchange.
struct Stub {
    sid: String,
    gates: Arc<(Mutex<Gates>, Condvar)>,
}

#[derive(Default)]
struct Gates {
    snapshot: bool,
    events: bool,
}

impl Stub {
    fn start(dir: &ControlDir, sid: &str) -> Self {
        std::fs::create_dir_all(&dir.0).unwrap();
        let socket = dir.0.join(format!("{sid}.sock"));
        std::fs::write(
            dir.0.join(format!("{sid}.json")),
            json!({
                "sid": sid,
                "pid": std::process::id(),
                "startedMs": 0,
                "access": "command",
                "socket": socket,
                "detached": true,
            })
            .to_string(),
        )
        .unwrap();
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let gates = Arc::new((Mutex::new(Gates::default()), Condvar::new()));
        let served = gates.clone();
        let named = sid.to_string();
        std::thread::spawn(move || serve(listener, &named, &served));
        Self {
            sid: sid.to_string(),
            gates,
        }
    }

    fn open_snapshot(&self) {
        self.open(|gates| gates.snapshot = true);
    }

    fn open_events(&self) {
        self.open(|gates| gates.events = true);
    }

    fn open(&self, f: impl FnOnce(&mut Gates)) {
        let (lock, cvar) = &*self.gates;
        f(&mut lock.lock().unwrap());
        cvar.notify_all();
    }
}

/// One connection of `sid`'s socket until it closes.
fn serve(
    listener: std::os::unix::net::UnixListener,
    sid: &str,
    gates: &Arc<(Mutex<Gates>, Condvar)>,
) {
    let Ok((stream, _)) = listener.accept() else {
        return;
    };
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    send(
        &mut writer,
        &envelope(
            sid,
            json!({
                "type": "hello",
                "session": "stub-session",
                "model": "local:m",
                "pid": std::process::id(),
                "access": "command",
            }),
        ),
    );
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = request["id"].as_str().unwrap_or_default().to_string();
        let result = match request["type"].as_str().unwrap_or_default() {
            "snapshot" => {
                wait(gates, |gates| gates.snapshot);
                json!({
                    "state": "idle",
                    "session": "stub-session",
                    "model": "local:m",
                    "queued": 0,
                    "messages": 2,
                    "lastSeq": 0,
                })
            }
            "history" => json!({
                "seq": 0,
                "messages": [
                    {"role": "user", "content": "question one"},
                    {
                        "role": "assistant",
                        "content": [{"type": "text", "text": "the earlier answer"}],
                        "provider": "local",
                        "model": "m",
                        "usage": {
                            "input": 0, "output": 0, "reasoning": 0,
                            "cacheRead": 0, "cacheWrite": 0,
                            "cache_read": 0, "cache_write": 0,
                        },
                        "stopReason": "end_turn",
                    },
                ],
            }),
            "events" => {
                wait(gates, |gates| gates.events);
                Value::Null
            }
            _ => Value::Null,
        };
        send(
            &mut writer,
            &envelope(
                sid,
                json!({"type": "reply", "id": id, "ok": true, "result": result}),
            ),
        );
    }
}

/// Until `open` of `gates` holds.
fn wait(gates: &Arc<(Mutex<Gates>, Condvar)>, open: impl Fn(&Gates) -> bool) {
    let (lock, cvar) = &**gates;
    let mut state = lock.lock().unwrap();
    while !open(&state) {
        state = cvar.wait(state).unwrap();
    }
}

/// One envelope line for `sid`, its body `extra` flattened in.
fn envelope(sid: &str, extra: Value) -> Value {
    let mut frame = json!({"v": 1, "sid": sid, "seq": 0, "ts": 0, "path": ["main"]});
    frame
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    frame
}

/// `frame` as one line on `writer`.
fn send(writer: &mut std::os::unix::net::UnixStream, frame: &Value) {
    let _ = writeln!(writer, "{frame}");
}

/// Whether `end`'s ECHO bit is on, as its modes stand.
#[expect(
    unsafe_code,
    reason = "tcgetattr(3) reads the pty slave's modes back off its own descriptor"
)]
fn echo(end: &OwnedFd) -> bool {
    use std::os::fd::AsRawFd;

    // SAFETY: `termios` is plain data, zeroed before `tcgetattr` fills it.
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `modes` is a valid out-pointer for the call.
    let got = unsafe { libc::tcgetattr(end.as_raw_fd(), &raw mut modes) };
    assert_eq!(got, 0);
    modes.c_lflag & libc::ECHO != 0
}

/// Waits until `end` stops echoing, up to 5 s.
fn echo_held_off(end: &OwnedFd) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if !echo(end) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// SIGINT to `pid`.
#[expect(unsafe_code, reason = "kill(2) sends the one signal")]
fn interrupt(pid: u32) {
    // SAFETY: `pid` is the attach child this test just spawned.
    let sent = unsafe { libc::kill(pid as libc::pid_t, libc::SIGINT) };
    assert_eq!(sent, 0);
}
