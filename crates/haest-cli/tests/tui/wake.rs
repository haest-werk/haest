//! `wake_on_arrival`: what arrives while the pane's composer is open (a
//! background job's end) starts its turn by itself, or with `off` waits
//! for Enter as it always did.

use serde_json::json;

use super::*;

/// The model starts a background job that ends 2 s later, and answers
/// `then` once for each turn after that.
fn job_then(name: &str, then: &[&str]) -> (Home, FakeModel) {
    let home = Home::new(name);
    let job = json!({"command": "sleep 2", "description": "wait", "run_in_background": true});
    let replies = [
        Reply::Tool("Bash".into(), job),
        Reply::Text("Started a job.".into()),
    ];
    let then = then.iter().map(|t| Reply::Text((*t).into()));
    let model = FakeModel::new(replies.into_iter().chain(then));
    home.serve(&model);
    (home, model)
}

/// The text of the last user turn `body` sent the model.
fn last_user(body: &Value) -> String {
    let messages = body["messages"].as_array().unwrap();
    let user = messages.iter().rev().find(|m| m["role"] == "user").unwrap();
    match &user["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    }
}

/// With the composer open and half a line typed in it, the job's end runs
/// its turn with no key pressed; the half-typed line stays in the composer
/// through that turn and goes as the human's own turn on Enter.
#[test]
fn an_arrival_under_the_open_composer_starts_its_turn_by_itself() {
    let (home, model) = job_then("tui-wake", &["The job is done.", "Got your line."]);
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(&home, &["--tools", "bash", "start a job"], &end);
    answer_the_panes_questions(&mut pty);
    let started = pty.wait_for(Duration::from_secs(30), |s| s.contains("Started a job."));
    assert!(started, "no first answer:\n{:?}", pty.screen());
    pty.type_keys("half typed");
    let woke = pty.wait_for(Duration::from_secs(30), |s| s.contains("The job is done."));
    assert!(woke, "the job's end waited for a key:\n{:?}", pty.screen());
    let woken = last_user(&model.requests()[2]);
    assert!(woken.contains("sleep 2"), "not the job's end: {woken}");
    // Drawn again under the woken turn's answer: still in the composer
    // (its words, the cursor moved over the blank between them).
    let kept = |s: &str| {
        s.rfind("The job is done.")
            .is_some_and(|at| words(&s[at..]).windows(2).any(|w| w == ["half", "typed"]))
    };
    assert!(
        pty.wait_for(Duration::from_secs(10), kept),
        "the composer lost the half-typed line:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\r");
    let mine = pty.wait_for(Duration::from_secs(30), |s| s.contains("Got your line."));
    assert!(mine, "the human's line never ran:\n{:?}", pty.screen());
    let sent = model.requests();
    assert_eq!(sent.len(), 4, "{:?}", pty.screen());
    assert_eq!(last_user(&sent[3]), "half typed");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// `wake_on_arrival = off`: the job's end waits for Enter in the pane, as
/// it always did. One Ctrl+D then warns of the turn that has not run.
#[test]
fn with_wake_on_arrival_off_an_arrival_waits_for_enter() {
    let (home, model) = job_then("tui-wake-off", &["ran a turn nobody pressed Enter for"]);
    let (mut pty, end) = sized(80, 24);
    let mut command = pane_command(&home, &["--tools", "bash", "start a job"], &end);
    command.env("HAEST_WAKE_ON_ARRIVAL", "off");
    let mut child = Reaped(command.spawn().unwrap());
    answer_the_panes_questions(&mut pty);
    let waits = |s: &str| s.contains("press Enter");
    let arrived = pty.wait_for(Duration::from_secs(30), waits);
    assert!(arrived, "the job's end never waited:\n{:?}", pty.screen());
    pty.type_keys("\x04");
    let warned = pty.wait_for(Duration::from_secs(10), |s| s.contains("have not run yet"));
    assert!(warned, "no warning:\n{:?}", pty.screen());
    assert_eq!(model.requests().len(), 2, "{:?}", pty.screen());
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    assert_eq!(model.requests().len(), 2, "quitting ran the turn");
}
