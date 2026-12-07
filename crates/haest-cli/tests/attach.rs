//! `haest attach` and the `background_session` setting, at a terminal: a
//! person types into a background session, detaches, comes back.

#![cfg(feature = "daemon")]

#[path = "attach/first.rs"]
mod first;
mod support;

use std::{
    os::fd::OwnedFd,
    process::{Command, Stdio},
    time::Duration,
};

use serde_json::json;
use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Reply,
    background::{Background, Peer},
    bash,
    pty::{Pty, sized},
    reaped::Reaped,
    ty,
};

/// `haest <args>` on the terminal whose other end is `end`, its control
/// sockets in `dir`.
fn terminal_command(home: &Home, dir: &ControlDir, args: &[&str], end: &OwnedFd) -> Command {
    let flag = dir.flag();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut command = home.command(&[args, &[flag.as_str()]].concat());
    command
        .env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    command
}

/// [`terminal_command`] started; killed and reaped when dropped.
fn on_the_terminal(home: &Home, dir: &ControlDir, args: &[&str], end: &OwnedFd) -> Reaped {
    Reaped(terminal_command(home, dir, args, end).spawn().unwrap())
}

/// How long a haest at the terminal has to exit once it is told to.
const EXIT_WAIT: Duration = Duration::from_secs(20);

/// Waits until `pty` shows `text` with the prompt after it; then a margin
/// for the line editor to finish opening it (raw mode, bracketed paste on)
/// before the caller types.
fn prompt_after(pty: &Pty, text: &str) {
    let ready = pty.wait_for(Duration::from_secs(30), |s| {
        s.rfind(text).is_some_and(|at| s[at..].contains("❯ "))
    });
    assert!(ready, "no prompt after {text:?}:\n{}", pty.screen());
    std::thread::sleep(Duration::from_millis(300));
}

/// `screen` with its SGR sequences (colours, bold) left out.
fn without_styles(screen: &str) -> String {
    let mut text = String::with_capacity(screen.len());
    let mut rest = screen;
    while let Some(at) = rest.find("\x1b[") {
        text.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        match after.find(|c: char| !(c.is_ascii_digit() || c == ';')) {
            Some(end) if after[end..].starts_with('m') => rest = &after[end + 1..],
            _ => {
                text.push_str("\x1b[");
                rest = after;
            }
        }
    }
    text + rest
}

/// Waits until the session's turns have ended with `messages` in history.
fn idle_with(dir: &ControlDir, sid: &str, messages: u64) {
    let mut peer = Peer::connect(dir, sid);
    peer.send(json!({"type": "events", "after": 0, "follow": true}));
    peer.until(|f| ty(f) == "status" && f["state"] == "idle" && f["messages"] == messages);
}

/// A person attaches, sees what ran without them, types a turn, and
/// detaches: the session goes on. Attached again, /stop ends it.
#[test]
fn attach_shows_what_ran_takes_a_turn_and_detaching_leaves_it_running() {
    let home = Home::new("attach-turn");
    let dir = ControlDir::new("atturn");
    let model = FakeModel::new([
        Reply::Text("answered while nobody watched".into()),
        Reply::Text("second answer".into()),
    ]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["first question"]);
    idle_with(&dir, &bg.sid, 2);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "answered while nobody watched");
    assert!(pty.screen().contains("Attached to"), "{}", pty.screen());
    pty.type_keys("again\n");
    prompt_after(&pty, "second answer");
    pty.type_keys("\x04");
    assert!(
        child.exits(EXIT_WAIT),
        "Ctrl+D did not detach:\n{}",
        pty.screen()
    );
    // Said as it left; the terminal may not have shown it yet.
    let said = pty.wait_for(EXIT_WAIT, |s| s.contains("Detached"));
    assert!(said, "{}", pty.screen());
    assert!(bg.runs(), "detaching ended the session");

    // Attached again (the one background session here: no id needed).
    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach"], &end);
    prompt_after(&pty, "second answer");
    pty.type_keys("/stop\n");
    assert!(
        child.exits(EXIT_WAIT),
        "/stop did not leave:\n{}",
        pty.screen()
    );
    let said = pty.wait_for(EXIT_WAIT, |s| s.contains("Stopped"));
    assert!(said, "{}", pty.screen());
    assert!(bg.ends(), "/stop did not end the session");
    assert_eq!(home.sessions().len(), 1);
}

/// Two terminals on one session: each sees the other's input and the
/// answer to it.
#[test]
fn two_terminals_see_each_others_input() {
    let home = Home::new("attach-two");
    let dir = ControlDir::new("attwo");
    let model = FakeModel::new([Reply::Text("an answer for both".into())]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &[]);

    let (mut one, end_one) = Pty::open();
    let mut first = on_the_terminal(&home, &dir, &["attach", bg.id()], &end_one);
    let (mut two, end_two) = Pty::open();
    let mut second = on_the_terminal(&home, &dir, &["attach", bg.id()], &end_two);
    prompt_after(&one, "Attached to");
    prompt_after(&two, "Attached to");
    one.type_keys("from the first terminal\n");
    prompt_after(&two, "an answer for both");
    assert!(
        without_styles(&two.screen()).contains("❯ from the first terminal"),
        "the other terminal's input is not shown:\n{}",
        two.screen()
    );
    prompt_after(&one, "an answer for both");
    for (pty, child) in [(&mut one, &mut first), (&mut two, &mut second)] {
        pty.type_keys("/detach\n");
        assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
    }
    assert!(bg.runs());
}

/// A line typed here comes back changed (the messages the `max_agent_turns`
/// gate held ride in ahead of it): it shows as it entered the conversation,
/// and the next line typed here still shows once, at the prompt.
#[test]
fn a_line_that_comes_back_changed_leaves_the_next_one_shown_once() {
    let home = Home::new("attach-changed");
    let dir = ControlDir::new("atchg");
    let model = FakeModel::new([
        Reply::Text("the agent's turn ran".into()),
        Reply::Text("first answer".into()),
        Reply::Text("second answer".into()),
    ]);
    home.serve(&model);
    let config = home.0.join(".config/haest/config.toml");
    std::fs::write(config, "max_agent_turns = 1\n").unwrap();
    let (bg, _) = Background::start(&home, &dir, &[]);
    // An agent's turn runs, and its next is held for the human's.
    let mut agent = Peer::connect(&dir, &bg.sid);
    for text in ["from an agent", "held for the human"] {
        let id = agent.send(json!({"type": "turn", "text": text, "origin": "agent"}));
        agent.reply(&id);
    }

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "the agent's turn ran");
    pty.type_keys("first line\n");
    prompt_after(&pty, "first answer");
    assert!(
        pty.screen().contains("held for the human"),
        "what rode in is not shown:\n{}",
        pty.screen()
    );
    pty.type_keys("second line\n");
    prompt_after(&pty, "second answer");
    // Once as typed at the prompt, once as the prompt's rows are drawn
    // again as the human's turn; never a third time from the stream.
    let shown = pty.screen().matches("second line").count();
    assert_eq!(shown, 2, "shown {shown} times:\n{}", pty.screen());
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// An approval the session asks is asked at the attached prompt, and the
/// next line answers it.
#[test]
fn an_approval_is_answered_at_the_attached_prompt() {
    let home = Home::new("attach-approve");
    let dir = ControlDir::new("atappr");
    let model = FakeModel::new([bash("rm -rf build"), Reply::Text("cleaned".into())]);
    home.serve(&model);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let args = ["--tools", "bash", "--approvals", "clean up"];
    let (bg, _) = Background::start(&home, &dir, &args);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "y (yes)");
    assert!(pty.screen().contains("rm -rf build"), "{}", pty.screen());
    pty.type_keys("y\n");
    prompt_after(&pty, "cleaned");
    assert!(
        !home.0.join("w/build").exists(),
        "the allowed command did not run"
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// In the pane, the turns that ran before attaching are drawn each row
/// from its start. The pane's start holds the terminal raw while it asks
/// the terminal about itself; a row drawn then ends in a bare line feed,
/// and the next starts where it stopped (a staircase).
#[test]
fn the_pane_draws_what_ran_before_each_row_from_its_start() {
    let home = Home::new("attach-pane");
    let dir = ControlDir::new("atpane");
    let model = FakeModel::new([
        Reply::Text("the first answer".into()),
        Reply::Text("the second answer".into()),
    ]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["question one"]);
    let mut peer = Peer::connect(&dir, &bg.sid);
    let id = peer.send(json!({"type": "turn", "text": "question two"}));
    peer.reply(&id);
    idle_with(&dir, &bg.sid, 4);

    let (mut pty, end) = sized(80, 24);
    let mut command = terminal_command(&home, &dir, &["attach", bg.id()], &end);
    let mut child = Reaped(command.env("HAEST_UI", "tui").spawn().unwrap());
    let asked = |q: &'static str| move |s: &str| s.contains(q);
    assert!(
        pty.wait_for(Duration::from_secs(30), asked("\x1b[c")),
        "the pane never asked about the keyboard:\n{:?}",
        pty.screen()
    );
    // A terminal slow to answer: a haest that draws while it waits has
    // drawn the turns by now (it waits 2 s for the answer).
    let _ = pty.wait_for(Duration::from_secs(1), asked("the second answer"));
    pty.type_keys("\x1b[?62c");
    assert!(
        pty.wait_for(Duration::from_secs(10), asked("\x1b[6n")),
        "the pane never asked where the cursor is:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[3;1R");
    prompt_after(&pty, "the second answer");
    let screen = pty.screen();
    let bare = screen
        .match_indices('\n')
        .find(|(at, _)| !screen[..*at].ends_with('\r'));
    assert!(
        bare.is_none(),
        "a row ends in a bare line feed:\n{screen:?}"
    );
    pty.type_keys("/detach\r");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// With `background_session` on (here its variable), a plain interactive
/// haest runs its conversation in the background and attaches: Ctrl+D
/// leaves it running.
#[test]
fn background_session_runs_an_interactive_haest_in_the_background() {
    let home = Home::new("attach-setting");
    let dir = ControlDir::new("atset");
    let model = FakeModel::new([Reply::Text("hello from a background session".into())]);
    home.serve(&model);

    let (mut pty, end) = Pty::open();
    let flag = dir.flag();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut child = Reaped(
        home.command(&["-m", "local:m", "-w", "real", flag.as_str()])
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .env("HAEST_BACKGROUND_SESSION", "true")
            .stdin(tty())
            .stdout(tty())
            .stderr(tty())
            .spawn()
            .unwrap(),
    );
    prompt_after(&pty, "Attached to");
    pty.type_keys("hi\n");
    prompt_after(&pty, "hello from a background session");
    pty.type_keys("\x04");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());

    let bg = Background::found(&dir, "");
    assert!(bg.runs(), "Ctrl+D ended the background session");

    // Its flag, resuming that session: it attaches to the one running.
    let mut peer = Peer::connect(&dir, &bg.sid);
    let id = peer.send(json!({"type": "snapshot"}));
    let session = peer.reply(&id)["result"]["session"]
        .as_str()
        .unwrap()
        .to_string();
    let (mut pty, end) = Pty::open();
    let args = [
        "--background-session",
        "-m",
        "local:m",
        "-w",
        "real",
        "--resume",
        &session,
    ];
    let mut child = on_the_terminal(&home, &dir, &args, &end);
    prompt_after(&pty, "hello from a background session");
    assert!(pty.screen().contains(bg.id()), "{}", pty.screen());
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
    let found = std::fs::read_dir(&dir.0).unwrap().filter(|e| {
        let name = e.as_ref().unwrap().file_name();
        name.to_string_lossy().ends_with(".json")
    });
    assert_eq!(found.count(), 1, "a second background session started");
}
