//! ANVIL blocks in an answer, as the `haest` binary handles them: the REPL
//! asks them once the turn has ended and sends the answer back as the
//! anvil-md crate's stamp; a run that answers once never asks.

mod support;

use std::{
    process::{Child, Command, Stdio},
    time::Duration,
};

use anvil_md::{Answer, Fence, StampOptions, parse};
use serde_json::Value;
use support::{FakeModel, Home, LOCAL_KEY, Parent, Reply, pty::Pty, ty};

const BLOCK: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";

/// What the choice asks, at the end of its line.
const ASKED: &str = "Type 1 to 2";

/// An answer that asks [`BLOCK`].
fn asking() -> Reply {
    Reply::Text(format!("Pick one.\n\n```anvil\n{BLOCK}\n```\n"))
}

/// The text of the last message of a request `body`, a user turn.
fn last_turn(body: &Value) -> String {
    let content = &body["messages"].as_array().unwrap().last().unwrap()["content"];
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    }
}

/// `haest` with `args` and `--anvil choice`, on the terminal `pty_end`.
fn haest_on(home: &Home, args: &[&str], pty_end: &std::os::fd::OwnedFd) -> Command {
    let tty = || Stdio::from(pty_end.try_clone().unwrap());
    let mut cmd = home.command(&[&["-m", "local:m", "--anvil", "choice"], args].concat());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    cmd
}

fn stop(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// The REPL asks the choice once the turn has ended; the row typed goes
/// back as the next user turn, holding exactly the crate's stamp.
#[test]
fn an_answered_choice_goes_back_as_the_crates_stamp() {
    let home = Home::new("anvil-repl");
    let model = FakeModel::new([asking(), Reply::Text("Staging it is.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let child = haest_on(&home, &["deploy"], &end).spawn().unwrap();
    drop(end);
    let asked = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    // Past the question's own start: only what is typed after it answers.
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("2\n");
    let next = asked && pty.wait_for(Duration::from_secs(30), |s| s.contains("Staging it is."));
    stop(child);
    assert!(next, "{}", pty.screen());
    let sent = model.requests();
    assert_eq!(sent.len(), 2, "{}", pty.screen());
    let block = &parse(BLOCK, Fence::Complete).blocks[0];
    let pick = Answer::Pick(vec!["stage".into()]);
    let stamp = block.stamp(&pick, &StampOptions::new()).unwrap().to_xml();
    let turn = last_turn(&sent[1]);
    assert!(turn.contains(&stamp), "{stamp}\nnot in\n{turn}");
}

/// Ctrl+D at the question leaves it: the prompt opens, and the line typed
/// there goes as it is, no stamp. The question is not asked again.
#[test]
fn ctrl_d_leaves_the_questions_for_a_reply_in_the_humans_words() {
    let home = Home::new("anvil-leave");
    let model = FakeModel::new([asking(), Reply::Text("Fine, neither.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let child = haest_on(&home, &["deploy"], &end).spawn().unwrap();
    drop(end);
    let asked = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("\x04");
    let left = asked && pty.wait_for(Duration::from_secs(10), |s| s.contains("unanswered"));
    // Past the prompt's own start (it asks the terminal where its cursor is).
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("neither, hold off\n");
    let next = left && pty.wait_for(Duration::from_secs(30), |s| s.contains("Fine, neither."));
    stop(child);
    assert!(next, "{}", pty.screen());
    let sent = model.requests();
    assert_eq!(last_turn(&sent[1]), "neither, hold off", "{}", pty.screen());
    assert_eq!(pty.screen().matches(ASKED).count(), 1, "{}", pty.screen());
}

/// `-p` (and `--json -p`) draws the answer and exits: one model call, no
/// question.
#[test]
fn a_run_that_answers_once_never_asks() {
    for (name, args) in [
        ("anvil-p", &["-p", "deploy"][..]),
        ("anvil-json", &["--json", "-p", "deploy"]),
    ] {
        let home = Home::new(name);
        let model = FakeModel::new([asking()]);
        home.serve(&model);
        let (pty, end) = Pty::open();
        let mut child = haest_on(&home, args, &end).spawn().unwrap();
        drop(end);
        let exited = (0..300).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            child.try_wait().unwrap().is_some()
        });
        stop(child);
        assert!(exited, "{args:?} still runs:\n{}", pty.screen());
        assert!(pty.screen().contains("Production"), "{}", pty.screen());
        assert!(
            !pty.screen().contains(ASKED),
            "{args:?} asked:\n{}",
            pty.screen()
        );
        assert_eq!(model.requests().len(), 1);
    }
}

/// `--stdio`: the answer's frames reach the parent, and nothing is asked.
#[test]
fn over_stdio_nothing_is_asked() {
    let home = Home::new("anvil-stdio");
    let model = FakeModel::new([asking()]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &["--anvil", "choice"]);
    parent.turn("t1", "deploy");
    let frames = parent.reply("t1");
    let (code, _) = parent.finish();
    assert_eq!(code, Some(0));
    assert!(frames.iter().all(|f| ty(f) != "ask"), "{frames:#?}");
    assert_eq!(model.requests().len(), 1);
}
