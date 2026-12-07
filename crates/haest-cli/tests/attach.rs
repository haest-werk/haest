//! `haest attach` and the `background_session` setting, at a terminal: a
//! person types into a background session, detaches, comes back.

#![cfg(feature = "daemon")]

#[path = "attach/first.rs"]
mod first;
#[path = "attach/pane.rs"]
mod pane;
mod support;

use std::{os::fd::OwnedFd, process::Command, time::Duration};

use serde_json::json;
use support::{
    ControlDir, FakeModel, HOLD_SH, Home, Reply,
    background::{Background, Peer},
    bash,
    pty::Pty,
    reaped::Reaped,
    session::{Seat, on_terminal},
    ty,
};

/// `haest <args>` on the terminal whose other end is `end`, its control
/// sockets in `dir`.
fn terminal_command(home: &Home, dir: &ControlDir, args: &[&str], end: &OwnedFd) -> Command {
    seated_command(home, dir, args, end, Seat::Detached)
}

/// [`terminal_command`], seated as `seat` says.
fn seated_command(
    home: &Home,
    dir: &ControlDir,
    args: &[&str],
    end: &OwnedFd,
    seat: Seat,
) -> Command {
    let flag = dir.flag();
    let mut command = home.command(&[args, &[flag.as_str()]].concat());
    on_terminal(&mut command, end, seat);
    command
}

/// [`terminal_command`] started; killed and reaped when dropped.
fn on_the_terminal(home: &Home, dir: &ControlDir, args: &[&str], end: &OwnedFd) -> Reaped {
    Reaped(terminal_command(home, dir, args, end).spawn().unwrap())
}

/// How long a haest at the terminal has to exit once it is told to.
const EXIT_WAIT: Duration = Duration::from_secs(20);

/// How an approval's question ends, asked here as one process asks it.
const ASKED: &str = "[y]es / [a]lways / [N]o: ";

/// Waits until `pty` shows an approval's question past byte `at` of what
/// it showed.
fn question_after(pty: &Pty, at: usize) {
    let shown = pty.wait_for(Duration::from_secs(30), |s| {
        s.get(at..).is_some_and(|after| after.contains(ASKED))
    });
    assert!(shown, "no approval asked:\n{}", pty.screen());
}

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

/// An approval the session asks is asked at the attached terminal as its
/// own question, and the line typed to it answers it.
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
    question_after(&pty, 0);
    assert!(pty.screen().contains("rm -rf build"), "{}", pty.screen());
    pty.answer_once_read("y\n");
    prompt_after(&pty, "cleaned");
    assert!(
        !home.0.join("w/build").exists(),
        "the allowed command did not run"
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// A yes typed at the attached prompt before an approval came up, its
/// Enter pressed as the approval shows, answers nothing, as at one
/// process's prompt: the prompt gives way to the approval with the yes
/// kept on it, the Enter is dropped with what was typed before the
/// question could be read, and the yes is still on the prompt after the
/// approval, sent as input by the next Enter.
#[test]
fn a_line_typed_before_an_approval_appears_does_not_answer_it() {
    let home = Home::new("attach-early");
    let dir = ControlDir::new("atearly");
    // The line steered into the turn rides in with its next step, or runs
    // a turn of its own if that step came first.
    let model = FakeModel::new([
        bash("rm -rf build"),
        Reply::Text("left it alone".into()),
        Reply::Text("got your line".into()),
    ]);
    home.serve(&model);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let (bg, _) = Background::start(&home, &dir, &["--tools", "bash", "--approvals"]);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "Attached to");
    pty.type_keys("yes");
    let typed = pty.wait_for(Duration::from_secs(30), |s| {
        s.rfind('❯').is_some_and(|at| s[at..].contains("yes"))
    });
    assert!(typed, "the line typed does not show:\n{}", pty.screen());
    // The approval comes up under the line typed (the turn's reply waits
    // for it: the peer stays connected, unread).
    let mut peer = Peer::connect(&dir, &bg.sid);
    peer.send(json!({"type": "turn", "text": "clean up"}));
    question_after(&pty, 0);
    pty.type_keys("\n");
    pty.answer_once_read("n\n");
    let kept = |s: &str| {
        let s = without_styles(s);
        s.rfind("left it alone")
            .is_some_and(|at| s[at..].contains("❯ yes"))
    };
    let back = pty.wait_for(Duration::from_secs(30), kept);
    assert!(back, "the yes is not back on the prompt:\n{}", pty.screen());
    assert!(
        home.0.join("w/build").exists(),
        "a yes typed before the approval allowed it:\n{}",
        pty.screen()
    );
    pty.type_keys("\n");
    let said = || -> Vec<String> {
        (model.requests().iter())
            .flat_map(|body| body["messages"].as_array().cloned().unwrap_or_default())
            .filter(|m| m["role"] == "user")
            .map(|m| m["content"].to_string())
            .collect()
    };
    let sent = |_: &str| said().iter().any(|m| m.contains("\"yes\""));
    assert!(
        pty.wait_for(Duration::from_secs(30), sent),
        "the line typed never went in as input: {:#?}",
        said()
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// An approval that comes while the human searches the history (Ctrl+R) is
/// never drawn meanwhile (rustyline prints nothing above a search), so a
/// `y` the search finds, Enter pressed on it, answers nothing: it is input,
/// and the approval is asked once the read is over, its answer read as in
/// one process (grace, typed-ahead dropped).
#[test]
fn a_yes_found_by_a_history_search_answers_no_approval() {
    let home = Home::new("attach-search");
    let dir = ControlDir::new("atsearch");
    let model = FakeModel::new([
        bash("rm -rf build"),
        Reply::Text("left it alone".into()),
        Reply::Text("got your line".into()),
    ]);
    home.serve(&model);
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let history = home.0.join(".local/share/haest/history");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(&history, "#V2\ny\n").unwrap();
    let (bg, _) = Background::start(&home, &dir, &["--tools", "bash", "--approvals"]);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "Attached to");
    pty.type_keys("\x12");
    let searching = pty.wait_for(Duration::from_secs(30), |s| s.contains("reverse-i-search"));
    assert!(searching, "Ctrl+R searched nothing:\n{}", pty.screen());
    // The approval comes up under the search (the turn's reply waits for
    // it: the peer stays connected, unread); a watcher sees it asked.
    let mut watcher = Peer::connect(&dir, &bg.sid);
    watcher.send(json!({"type": "events", "after": 0, "follow": true}));
    let mut peer = Peer::connect(&dir, &bg.sid);
    peer.send(json!({"type": "turn", "text": "clean up"}));
    watcher.until(|f| ty(f) == "approval_ask");
    // Well past any grace: only an answer read as one process reads it
    // keeps this `y` from being a yes.
    std::thread::sleep(Duration::from_secs(1));
    let before = pty.screen().len();
    pty.type_keys("y");
    pty.type_keys("\n");
    let asked_or_ran = |s: &str| {
        s.get(before..).is_some_and(|after| after.contains(ASKED))
            || !home.0.join("w/build").exists()
    };
    pty.wait_for(Duration::from_secs(30), asked_or_ran);
    assert!(
        home.0.join("w/build").exists(),
        "a y the search found answered an approval never drawn:\n{}",
        pty.screen()
    );
    question_after(&pty, before);
    pty.answer_once_read("n\n");
    prompt_after(&pty, "left it alone");
    assert!(home.0.join("w/build").exists(), "{}", pty.screen());
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// A background job's end under the attached prompt runs its turn with no
/// key pressed, as in one process (PLAN D93, D94): the background session
/// holds nothing, the turn is drawn above the prompt, the line typed half
/// way is still there after it, and Enter sends it whole. Nothing says the
/// arrival waits for Enter.
#[test]
fn an_arrival_under_the_attached_prompt_runs_with_no_key() {
    let home = Home::new("attach-wake");
    let dir = ControlDir::new("atwake");
    let until_go = "until [ -e go ]; do sleep 0.05; done";
    let job = json!({"command": until_go, "description": "wait", "run_in_background": true});
    let model = FakeModel::new([
        Reply::Tool("Bash".into(), job),
        Reply::Text("Started it.".into()),
        Reply::Text("Woke on its own.".into()),
        Reply::Text("Got your line.".into()),
    ]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["--tools", "bash", "start it"]);

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "Started it.");
    pty.type_keys("half typed");
    std::fs::write(home.0.join("w/go"), "").unwrap();
    let kept = |s: &str| {
        let s = without_styles(s);
        s.rfind("Woke on its own.")
            .is_some_and(|at| s[at..].contains("❯ half typed"))
    };
    let woke = pty.wait_for(Duration::from_secs(30), kept);
    assert!(woke, "no turn, or the line is gone:\n{}", pty.screen());
    assert!(!pty.screen().contains("press Enter"), "{}", pty.screen());
    pty.type_keys("\n");
    prompt_after(&pty, "Got your line.");
    let last = |body: &serde_json::Value| body["messages"].as_array().unwrap().last().cloned();
    let sent: Vec<String> = (model.requests().iter())
        .filter_map(last)
        .map(|m| m["content"].to_string())
        .collect();
    let woke_on = sent.iter().position(|m| m.contains(until_go));
    let then = sent.iter().position(|m| m.contains("half typed"));
    assert!(woke_on.is_some() && woke_on < then, "{sent:#?}");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// A line typed at the attached prompt while the turn's model call runs
/// joins that turn; Ctrl+C then stops it before the model read the line,
/// and the line comes back to the prompt that sent it, unrun (T57). A
/// second terminal on the session never shows it: it never entered the
/// conversation. Without the Ctrl+C the model call ends, and the turn
/// goes on with the line: the next call reads it, and both terminals
/// show it.
#[test]
fn a_line_a_stopped_turn_never_read_comes_back_to_the_prompt_that_sent_it() {
    for stop in [true, false] {
        let home = Home::new(&format!("attach-given-back-{stop}"));
        let dir = ControlDir::new(&format!("atback{}", u8::from(stop)));
        // The first call waits for `release` (after saying it was called);
        // the next answers at once.
        let (called, calls) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let mut first = true;
        let model = FakeModel::routed(move |_| {
            if std::mem::take(&mut first) {
                let _ = called.send(());
                let _ = released.recv_timeout(Duration::from_secs(60));
                return Some(Reply::Text("first done".into()));
            }
            Some(Reply::Text("read the line".into()))
        });
        home.serve(&model);
        let (bg, _) = Background::start(&home, &dir, &[]);

        let (mut one, end_one) = Pty::open();
        let _first = on_the_terminal(&home, &dir, &["attach", bg.id()], &end_one);
        let (two, end_two) = Pty::open();
        let _second = on_the_terminal(&home, &dir, &["attach", bg.id()], &end_two);
        prompt_after(&one, "Attached to");
        prompt_after(&two, "Attached to");
        one.type_keys("start\n");
        // The model call runs: a line sent now waits in the turn, unread.
        calls.recv_timeout(Duration::from_secs(30)).unwrap();
        let since = one.screen().len();
        one.type_keys("sent meanwhile\n");
        let sent = one.wait_for(Duration::from_secs(30), |s| {
            s.get(since..).is_some_and(|s| s.matches("❯ ").count() >= 2)
        });
        assert!(sent, "the prompt never opened again:\n{}", one.screen());
        let since = one.screen().len();
        if stop {
            one.type_keys("\x03");
        } else {
            release.send(()).unwrap();
        }
        let shown = |s: &str| {
            let s = without_styles(s.get(since..).unwrap_or(""));
            if stop {
                s.rfind("❯ ")
                    .is_some_and(|at| s[at..].contains("sent meanwhile"))
            } else {
                s.contains("read the line")
            }
        };
        let seen = one.wait_for(Duration::from_secs(30), shown);
        assert!(seen, "stop {stop}:\n{}", one.screen());
        let other = if stop { "interrupted" } else { "read the line" };
        let ended = two.wait_for(Duration::from_secs(30), |s| s.contains(other));
        assert!(ended, "stop {stop}:\n{}", two.screen());
        let read = model
            .requests()
            .iter()
            .any(|r| r.to_string().contains("sent meanwhile"));
        let shows = without_styles(&two.screen()).contains("sent meanwhile");
        assert_eq!(
            (read, shows),
            (!stop, !stop),
            "stop {stop}:\n{}",
            two.screen()
        );
        let _ = release.send(());
    }
}

/// Ctrl+C at the attached prompt stops the turn that runs and says a
/// second detaches; one in the same turn, which a call that holds its
/// output keeps running (`hold.sh`), detaches, as one process quits there
/// (PLAN D94, review N3). The session runs on.
#[test]
fn a_second_ctrl_c_in_a_turn_detaches() {
    let home = Home::new("attach-ctrl-c-twice");
    let dir = ControlDir::new("atcc2");
    let model = FakeModel::new([bash("sh hold.sh"), Reply::Text("held".into())]);
    home.serve(&model);
    std::fs::write(home.0.join("w/hold.sh"), HOLD_SH).unwrap();
    let args = ["--tools", "bash", "hold it"];
    let (bg, _) = Background::start(&home, &dir, &args);
    let held = home.0.join("w/held");

    let (mut pty, end) = Pty::open();
    let mut child = on_the_terminal(&home, &dir, &["attach", bg.id()], &end);
    prompt_after(&pty, "Attached to");
    let holds = pty.wait_for(Duration::from_secs(30), |_| held.exists());
    assert!(holds, "the call never ran:\n{}", pty.screen());
    pty.type_keys("\x03");
    prompt_after(&pty, "Stopping the turn... (Ctrl+C again to detach)");
    pty.type_keys("\x03");
    assert!(
        child.exits(EXIT_WAIT),
        "a second Ctrl+C did not detach:\n{}",
        pty.screen()
    );
    let said = pty.wait_for(EXIT_WAIT, |s| s.contains("Detached from"));
    assert!(said, "{}", pty.screen());
    assert!(bg.runs(), "detaching ended the session");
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
    let mut cmd = home.command(&["-m", "local:m", "-w", "real", flag.as_str()]);
    cmd.env("HAEST_BACKGROUND_SESSION", "true");
    on_terminal(&mut cmd, &end, Seat::Detached);
    let mut child = Reaped(cmd.spawn().unwrap());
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
