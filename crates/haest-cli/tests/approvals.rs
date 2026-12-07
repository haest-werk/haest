//! A run at a terminal with a `command` control socket puts each approval
//! ask to the human at the terminal AND to the socket's peers: the first
//! answer wins, and the other side stops asking.

mod support;

use std::{
    io::{BufRead, BufReader, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::PathBuf,
    process::Stdio,
    sync::mpsc,
    time::Duration,
};

use haest::wire::{AskKind, Outbound};
use serde_json::{Value, json};
use support::{
    ControlDir, FakeModel, HIDDEN, Home, LOCAL_KEY, Reply, SCRIPT, TOO_LONG, asking, bash,
    pty::{Pty, sized},
    reaped::Reaped,
    script_lines,
    two_ways::screen::{COLS, ROWS, Screen, emulated},
    ty,
};

/// How the terminal's question ends, right where the answer goes.
const ASKED: &str = "[y]es / [a]lways / [N]o: ";

/// A project whose neighbour `victim` the model wants gone: it asks to run
/// `rm -rf ../victim`, then waits 3 s (`sleep 3`, which needs no approval:
/// the run is still there for a late answer), then says it is done.
fn victim_run(name: &str) -> (Home, FakeModel, PathBuf) {
    let home = Home::new(name);
    let victim = home.0.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("keep.txt"), "x").unwrap();
    let model = FakeModel::new([
        bash("rm -rf ../victim"),
        bash("sleep 3"),
        Reply::Text("done".into()),
    ]);
    home.serve(&model);
    (home, model, victim)
}

/// `haest -p` in the real workspace on the terminal `pty_end`, its control
/// socket `command` in `dir`; killed and reaped when dropped.
fn at_the_terminal(home: &Home, dir: &ControlDir, pty_end: &OwnedFd) -> Reaped {
    let flag = dir.flag();
    let args = [
        "-p",
        "clean up",
        "-m",
        "local:m",
        "--workspace",
        "real",
        "--tools",
        "bash",
        "--control-socket",
        "command",
        flag.as_str(),
    ];
    let on_the_terminal = || Stdio::from(pty_end.try_clone().unwrap());
    Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on_the_terminal())
            .stdout(on_the_terminal())
            .stderr(on_the_terminal())
            .spawn()
            .unwrap(),
    )
}

/// A program on the control socket that follows the stream.
struct SocketPeer {
    conn: UnixStream,
    frames: mpsc::Receiver<Value>,
}

impl SocketPeer {
    fn follow(dir: &ControlDir) -> Self {
        let socket = dir.0.join(format!("{}.sock", dir.sid()));
        let mut conn = UnixStream::connect(socket).unwrap();
        let events = json!({"v": 1, "id": "e1", "type": "events", "after": 0, "follow": true});
        writeln!(conn, "{events}").unwrap();
        let read = BufReader::new(conn.try_clone().unwrap());
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            for line in read.lines().map_while(Result::ok) {
                let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if tx.send(frame).is_err() {
                    return;
                }
            }
        });
        Self { conn, frames }
    }

    /// Frames up to and including the first `stop` matches.
    fn until(&self, stop: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            match self.frames.recv_timeout(Duration::from_secs(30)) {
                Ok(frame) => {
                    let done = stop(&frame);
                    seen.push(frame);
                    if done {
                        return seen;
                    }
                }
                Err(e) => panic!("{e} waiting; seen: {seen:#?}"),
            }
        }
    }

    fn answer(&mut self, id: &str, ask: &Value, answer: &str) {
        let line =
            json!({"v": 1, "id": id, "type": "approval_answer", "ask": ask, "answer": answer});
        writeln!(self.conn, "{line}").unwrap();
    }
}

/// Types `keys` once the question takes keys (it drops what was typed
/// before it, [`Pty::wait_for_flushes`]: one more drop than `since`, the
/// count taken before it was asked): the frame in which `peer` sees the ask
/// answered.
fn answer_at(pty: &mut Pty, keys: &str, peer: &SocketPeer, since: usize) -> Value {
    let takes = pty.wait_for_flushes(Duration::from_secs(30), since + 1);
    assert!(takes, "the question never took a key:\n{}", pty.screen());
    pty.type_keys(keys);
    peer.until(|f| ty(f) == "approval_answered").pop().unwrap()
}

/// How long haest has to exit once its question is answered.
const EXIT_WAIT: Duration = Duration::from_secs(30);

/// The peer answers while the question waits at the terminal: the terminal
/// stops waiting and says another program answered, the call is denied, and
/// the stream names the call the ask held up and who answered it.
#[test]
fn a_peer_answers_the_terminals_question() {
    let (home, _model, victim) = victim_run("ask-peer");
    let dir = ControlDir::new("askpeer");
    let (pty, end) = Pty::open();
    let mut child = at_the_terminal(&home, &dir, &end);
    let mut peer = SocketPeer::follow(&dir);

    let asked = peer.until(|f| ty(f) == "approval_ask").pop().unwrap();
    assert_eq!(asked["toolCallId"], "call-1", "{asked}");
    let drawn = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(drawn, "the terminal never asked:\n{}", pty.screen());
    peer.answer("a1", &asked["ask"], "deny");

    let frames = peer.until(|f| ty(f) == "approval_answered");
    let answered = frames.last().unwrap();
    assert_eq!(
        (&answered["ask"], &answered["answer"], &answered["by"]),
        (&asked["ask"], &json!("deny"), &json!("peer")),
        "{answered}"
    );
    let twin = frames.iter().find(|f| ty(f) == "ask").unwrap();
    assert_eq!(twin["approval"], asked["ask"], "{twin}");
    // An approval: a watcher draws it as the warning it is.
    let read: Outbound = serde_json::from_value(twin.clone()).unwrap();
    let warns = matches!(read, Outbound::Ask(q) if q.kind == AskKind::Permission);
    assert!(warns, "{twin}");
    let left = child.exits(EXIT_WAIT);
    // Said before haest exited; the terminal may not have shown it yet.
    let said = pty.wait_for(EXIT_WAIT, |s| s.contains("Another program denied it."));
    let screen = pty.screen();
    assert!(left, "the terminal still waits for its answer:\n{screen}");
    assert!(victim.exists(), "../victim is gone:\n{screen}");
    assert!(said, "{screen}");
}

/// The human answers at the terminal: the peer is told at once who answered,
/// and its own answer after that is refused.
#[test]
fn the_terminal_answers_and_the_peer_is_told() {
    let (home, _model, victim) = victim_run("ask-term");
    let dir = ControlDir::new("askterm");
    let (mut pty, end) = Pty::open();
    let flushed = pty.flushes();
    let mut child = at_the_terminal(&home, &dir, &end);
    let mut peer = SocketPeer::follow(&dir);

    let asked = peer.until(|f| ty(f) == "approval_ask").pop().unwrap();
    let drawn = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(drawn, "the terminal never asked:\n{}", pty.screen());
    let frame = answer_at(&mut pty, "n\n", &peer, flushed);
    assert_eq!(
        (&frame["ask"], &frame["answer"], &frame["by"]),
        (&asked["ask"], &json!("deny"), &json!("terminal")),
        "{frame}"
    );
    peer.answer("late", &asked["ask"], "allow");
    let reply = peer
        .until(|f| ty(f) == "reply" && f["id"] == "late")
        .pop()
        .unwrap();
    assert_eq!(reply["ok"], false, "a late answer was taken: {reply}");
    let left = child.exits(EXIT_WAIT);
    assert!(left, "haest still runs:\n{}", pty.screen());
    assert!(victim.exists(), "../victim is gone:\n{}", pty.screen());
}

/// A mod's ask whose description would push what is asked off a screen 100
/// by 60 if drawn whole ([`TOO_LONG`]): the question counts blank lines
/// and cuts what still does not fit, so where the description starts and
/// where it ends are on the screen when it is asked.
#[test]
fn a_mods_ask_shows_where_its_description_starts_and_ends() {
    for (i, (description, start, end)) in TOO_LONG.into_iter().enumerate() {
        let bytes = asked_with(&format!("ask-too-long-{i}"), description);
        let screen = emulated(&bytes).screen().contents();
        for shown in ["Allow Bash?", start, end] {
            assert!(
                screen.contains(shown),
                "{shown} is not on the screen:\n{screen}"
            );
        }
    }
}

/// A mod's ask too long for the screen ([`SCRIPT`]) is drawn whole above
/// what fits: every line of it, the one a cut leaves out ([`HIDDEN`])
/// too, is in the terminal's scrollback when it is asked.
#[test]
fn a_mods_ask_too_long_for_the_screen_is_drawn_whole_above_it() {
    let bytes = asked_with("ask-whole-above", SCRIPT);
    let screen = emulated(&bytes).screen().contents();
    assert!(!screen.contains(HIDDEN), "nothing is cut:\n{screen}");
    let all = Screen::of(&bytes).text();
    for line in script_lines() {
        assert!(all.contains(&line), "{line} is drawn nowhere:\n{all}");
    }
}

/// What the terminal was sent by the time it asked a mod's ask with
/// `description` (JavaScript, [`asking`]) at a print run in home `name`.
fn asked_with(name: &str, description: &str) -> Vec<u8> {
    let home = Home::new(name);
    home.with_mod("ask.js", &asking(description));
    let model = FakeModel::new([bash("ls"), Reply::Text("done".into())]);
    home.serve(&model);
    let (pty, pty_end) = sized(COLS, ROWS);
    let args = [
        "-p",
        "list the files",
        "-m",
        "local:m",
        "--workspace",
        "real",
        "--tools",
        "bash",
        "--mods",
    ];
    let on_the_terminal = || Stdio::from(pty_end.try_clone().unwrap());
    let _child = Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on_the_terminal())
            .stdout(on_the_terminal())
            .stderr(on_the_terminal())
            .spawn()
            .unwrap(),
    );
    let drawn = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(drawn, "the terminal never asked:\n{}", pty.screen());
    pty.bytes()
}

/// `y`, then Ctrl+D, at the question answers nothing: Ctrl+D means leave,
/// and a line the human did not end with Enter is no answer. The call is
/// denied, and never runs.
#[test]
fn a_key_then_ctrl_d_is_no_answer() {
    let (home, _model, victim) = victim_run("ask-eof");
    let dir = ControlDir::new("askeof");
    let (mut pty, end) = Pty::open();
    let flushed = pty.flushes();
    let mut child = at_the_terminal(&home, &dir, &end);
    let peer = SocketPeer::follow(&dir);

    let asked = peer.until(|f| ty(f) == "approval_ask").pop().unwrap();
    let drawn = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(drawn, "the terminal never asked:\n{}", pty.screen());
    let frame = answer_at(&mut pty, "y\x04", &peer, flushed);
    assert_eq!(
        (&frame["ask"], &frame["answer"], &frame["by"]),
        (&asked["ask"], &json!("deny"), &json!("terminal")),
        "{frame}"
    );
    let left = child.exits(EXIT_WAIT);
    assert!(left, "haest still runs:\n{}", pty.screen());
    assert!(victim.exists(), "../victim is gone:\n{}", pty.screen());
}
