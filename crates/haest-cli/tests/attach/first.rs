//! The first frame `haest attach` draws (PLAN D94): the conversation so
//! far, whatever the ring still keeps of it, and a turn that runs as the
//! terminal attaches, its open approval ask included.

use super::*;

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
    assert!(!screen.contains("not shown"), "a gap is said:\n{screen}");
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
    prompt_after(&pty, "y (yes)");
    assert_eq!(shown(&pty, "clean up"), 1, "{}", pty.screen());
    pty.type_keys("y\n");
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

/// Attached while a turn runs, Ctrl+C stops it: the terminal knows from
/// its first frame that one runs.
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
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "y (yes)");
    pty.type_keys("\x03");
    let ended = waiting.until(|f| ty(f) == "turn_end").pop().unwrap();
    assert_eq!(ended["stopReason"], "aborted", "{ended}");
    assert!(home.0.join("w/build").exists(), "the call ran");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}
