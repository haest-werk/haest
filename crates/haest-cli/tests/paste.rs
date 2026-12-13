//! Lines pasted at the line prompt: the terminal brackets a paste
//! (`ESC [200~` .. `ESC [201~`), and the pasted lines land in the prompt as
//! one entry for the human to read and send, never as a turn each.

mod support;

use std::time::Duration;

use serde_json::json;

use support::{
    FakeModel, Home, Reply, first_user,
    pty::Pty,
    reaped::Reaped,
    session::{Seat, on_terminal},
};

/// How long a test waits for anything haest shows.
const WAIT: Duration = Duration::from_secs(30);

/// A bracketed paste of three lines at an open prompt, then Enter: one
/// turn, all three lines. Coverage, not a regression test: the line editor
/// has always taken a bracketed paste at its own prompt as one entry.
#[test]
fn a_pasted_block_is_one_entry_not_a_turn_per_line() {
    pasted_then_enter("paste-line", "\x1b[200~one\ntwo\nthree\x1b[201~");
}

/// `paste` at the line prompt, then Enter: no turn before Enter, then one
/// turn with all three lines.
fn pasted_then_enter(name: &str, paste: &str) {
    let home = Home::new(name);
    let model = FakeModel::new([Reply::Text("ok".into()), Reply::Text("ok".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut cmd = home.command(&["-m", "local:m", "--ui", "line"]);
    on_terminal(&mut cmd, &end, Seat::Foreground);
    let haest = Reaped(cmd.spawn().unwrap());
    drop(end);

    assert!(pty.at_prompt(0, WAIT, paste), "{}", pty.screen());
    // Long enough for a line the paste ended to reach the model.
    std::thread::sleep(Duration::from_secs(2));
    let early = model.requests().len();
    let since = pty.screen().len();
    pty.type_keys("\r");
    let answered = pty.wait_for(WAIT, |s| s[since..].contains("ok"));
    let requests = model.requests();
    let screen = pty.screen();
    drop(haest);
    assert_eq!(early, 0, "the paste sent a turn on its own: {screen:?}");
    assert!(answered, "{screen:?}");
    assert_eq!(requests.len(), 1, "{screen:?}");
    let user = first_user(&requests[0]);
    assert!(user.contains(r"one\ntwo\nthree"), "{user}");
}

/// A paste made while a turn runs (the line editor has the terminal, and
/// bracketed paste, only at the prompt) waits as one entry: when the prompt opens it
/// holds all three lines, and none of them was sent as a turn of its own.
#[test]
fn a_paste_made_while_a_turn_runs_is_one_entry_at_the_next_prompt() {
    let home = Home::new("paste-ahead");
    let sleep = json!({"command": "sleep 3", "description": "wait"});
    let model = FakeModel::new([
        Reply::Tool("Bash".into(), sleep),
        Reply::Text("done".into()),
        Reply::Text("ok".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut cmd = home.command(&[
        "-m",
        "local:m",
        "--ui",
        "line",
        "--workspace",
        "real",
        "--tools",
        "bash",
    ]);
    on_terminal(&mut cmd, &end, Seat::Foreground);
    let haest = Reaped(cmd.spawn().unwrap());
    drop(end);

    assert!(pty.at_prompt(0, WAIT, "go\r"), "{}", pty.screen());
    // The turn runs `sleep 3`, the spinner naming it by its description
    // (T165): the prompt is closed, the terminal cooked.
    assert!(
        pty.wait_for(WAIT, |s| s.contains("Bash wait")),
        "{}",
        pty.screen()
    );
    pty.paste("one\ntwo\nthree");
    let since = pty.screen().len();
    assert!(pty.at_prompt(since, WAIT, ""), "{}", pty.screen());
    // Long enough for a line the paste ended to reach the model.
    std::thread::sleep(Duration::from_secs(2));
    let early = model.requests().len();
    let since = pty.screen().len();
    pty.type_keys("\r");
    let answered = pty.wait_for(WAIT, |s| s[since..].contains("ok"));
    let requests = model.requests();
    let screen = pty.screen();
    drop(haest);
    assert_eq!(early, 2, "the paste sent a turn on its own: {screen:?}");
    assert!(answered, "{screen:?}");
    assert_eq!(requests.len(), 3, "{screen:?}");
    let last = requests[2]["messages"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let user = last
        .iter()
        .rfind(|m| m["role"] == "user")
        .map(|m| m["content"].to_string());
    assert!(
        user.is_some_and(|u| u.contains(r"one\ntwo\nthree")),
        "{screen:?}"
    );
}

/// An approval is asked at the terminal a line at a time, so a `y` pasted
/// to it is yes, whether or not the terminal brackets a paste: haest keeps
/// bracketed paste on between prompts, and not while a question reads.
#[test]
fn a_pasted_yes_answers_an_approval() {
    let home = Home::new("paste-yes");
    let victim = home.0.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let rm = json!({"command": "rm -rf ../victim", "description": "clean up"});
    let model = FakeModel::new([Reply::Tool("Bash".into(), rm), Reply::Text("done".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut cmd = home.command(&[
        "-m",
        "local:m",
        "--ui",
        "line",
        "--workspace",
        "real",
        "--tools",
        "bash",
    ]);
    on_terminal(&mut cmd, &end, Seat::Foreground);
    let haest = Reaped(cmd.spawn().unwrap());
    drop(end);

    let flushed = pty.flushes();
    assert!(pty.at_prompt(0, WAIT, "go\r"), "{}", pty.screen());
    let asked = "[y]es / [a]lways / [N]o: ";
    assert!(
        pty.wait_for(WAIT, |s| s.contains(asked)),
        "{}",
        pty.screen()
    );
    // What was typed before the question could be read is dropped: the
    // paste goes once it has been.
    let dropped = pty.wait_for_flushes(WAIT, flushed + 1);
    assert!(dropped, "{}", pty.screen());
    pty.paste("y\n");
    let gone = pty.wait_for(WAIT, |_| !victim.exists());
    let screen = pty.screen();
    drop(haest);
    assert!(gone, "a pasted y did not answer yes: {screen:?}");
}
