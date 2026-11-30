//! EXPERIMENTAL durable turns that wait, as the binary runs them: print
//! mode's exit code, and an event sent to a running haest.

mod support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{FakeModel, Home, LOCAL_KEY, Reply, stderr};

fn wait(input: Value) -> Reply {
    Reply::Tool("Wait".into(), input)
}

/// The user message a request starts from: whose request it is.
fn first_user(body: &Value) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let user = messages.iter().find(|m| m["role"] == "user");
    user.map(|m| m["content"].to_string()).unwrap_or_default()
}

/// A background subagent's answer that comes in while print mode settles
/// ends main's wait early, and main goes on to its end: the run exits as
/// that last turn ended, not 75 for a conversation that no longer waits.
#[test]
fn print_mode_exits_as_the_last_turn_ended_when_a_wait_ended_while_it_settled() {
    let home = Home::new("waits-settled");
    let mut main_calls = 0;
    let model = FakeModel::routed(move |body| {
        if first_user(body).contains("SUBTASK") {
            // Main's turn has ended waiting by the time this answers.
            std::thread::sleep(Duration::from_millis(1500));
            return Some(Reply::Text("sub done".into()));
        }
        main_calls += 1;
        Some(match main_calls {
            1 => Reply::Tool(
                "Agent".into(),
                json!({"description": "sub", "prompt": "SUBTASK: say done", "run_in_background": true}),
            ),
            2 => wait(json!({"seconds": 3600, "reason": "the subagent"})),
            _ => Reply::Text("all done".into()),
        })
    });
    home.serve(&model);
    let args = [
        "--durable",
        "--approvals=false",
        "--agents",
        "-p",
        "start it",
        "-m",
        "local:m",
    ];
    let out = home.haest(&args, &[LOCAL_KEY]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("all done"),
        "main went on: {said}\n{}",
        stderr(&out)
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

fn session_id(home: &Home) -> String {
    let files = home.sessions();
    assert_eq!(files.len(), 1, "{files:?}");
    files[0].file_stem().unwrap().to_str().unwrap().to_string()
}

/// `-p` does not wait: a turn that waits exits 75 and says how to go on.
/// A resume after its time, asking nothing, goes on with it and exits as it
/// ended; one sent its event with `--wake` too.
#[test]
fn a_waiting_print_run_exits_75_and_a_resume_goes_on_with_it() {
    let home = Home::new("waits-resume");
    let model = FakeModel::new([
        wait(json!({"seconds": 1, "event": "go", "reason": "a moment"})),
        Reply::Text("went on".into()),
        wait(json!({"event": "go", "reason": "the go"})),
        Reply::Text("went on again".into()),
    ]);
    home.serve(&model);
    let print = |extra: &[&str]| {
        let args = [extra, &["--durable", "-p", "-m", "local:m"]].concat();
        home.haest(&args, &[LOCAL_KEY])
    };
    let out = print(&["wait a moment"]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    assert!(stderr(&out).contains("--wake go -p"), "{}", stderr(&out));
    let id = session_id(&home);

    std::thread::sleep(Duration::from_millis(1200));
    let out = print(&["--resume", &id]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("went on"));

    let out = print(&["--resume", &id, "wait for go"]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    let out = print(&["--resume", &id, "--wake", "go={\"build\":7}"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let sent = model.requests();
    let last = sent.last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .last()
        .cloned();
    assert!(
        last.unwrap().to_string().contains("build"),
        "the model read the payload"
    );
}
