//! EXPERIMENTAL durable turns that wait, as the binary runs them: print
//! mode's exit code, and an event sent to a running haest.

mod support;

use std::time::Duration;

use serde_json::{Value, json};
use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Parent, Reply, bash, ctl, first_user, stderr, ty,
};

fn wait(input: Value) -> Reply {
    Reply::Tool("Wait".into(), input)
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
        "-w",
        "real",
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

/// `--durable` in the sandbox (the default workspace) is refused before
/// anything starts: the sandbox's edits are in memory, and a resumed turn
/// would not find them. It says which flag to give instead.
#[test]
fn durable_in_the_sandbox_is_refused_before_anything_starts_and_names_w_real() {
    let home = Home::new("waits-sandbox");
    let model = FakeModel::new([Reply::Text("never".into())]);
    home.serve(&model);
    let out = home.haest(&["--durable", "-p", "hi", "-m", "local:m"], &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(2), "{}", stderr(&out));
    assert!(stderr(&out).contains("-w real"), "{}", stderr(&out));
    assert!(model.requests().is_empty(), "no turn ran");
    assert!(home.sessions().is_empty(), "no session was written");
}

fn session_id(home: &Home) -> String {
    let files = home.sessions();
    assert_eq!(files.len(), 1, "{files:?}");
    files[0].file_stem().unwrap().to_str().unwrap().to_string()
}

/// The words of the command `said` prints that starts with `haest
/// --resume` and ends with `-p`, `haest` left out: one with no quoting.
fn hinted(said: &str, with: &str) -> Vec<String> {
    let at = said
        .match_indices("haest --resume")
        .map(|(at, _)| &said[at..]);
    let command = (at.map(|rest| &rest[..rest.find(" -p").unwrap() + 3]))
        .find(|c| c.contains(with))
        .unwrap_or_else(|| panic!("no hinted command with {with}: {said}"));
    command.split(' ').skip(1).map(String::from).collect()
}

/// The commands the hint prints go on as printed: after its time, and with
/// its event. A durable run on the command line is in the real workspace,
/// so each says `-w real`.
#[test]
fn the_commands_the_hint_prints_go_on_as_printed() {
    let home = Home::new("waits-hint");
    let model = FakeModel::new([
        wait(json!({"seconds": 1, "event": "go", "reason": "a moment"})),
        Reply::Text("went on".into()),
        wait(json!({"event": "go", "reason": "the go"})),
        Reply::Text("went on again".into()),
    ]);
    home.serve(&model);
    let args = ["--durable", "-w", "real", "-p", "wait", "-m", "local:m"];
    let out = home.haest(&args, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    std::thread::sleep(Duration::from_millis(1200));
    let after_its_time = hinted(&stderr(&out), "--durable -");
    let words: Vec<&str> = after_its_time.iter().map(String::as_str).collect();
    let out = home.haest(&words, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{words:?}: {}", stderr(&out));

    let id = session_id(&home);
    let resume = [
        "--resume",
        &id,
        "--durable",
        "-w",
        "real",
        "-p",
        "wait for go",
    ];
    let out = home.haest(&resume, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    let with_its_event = hinted(&stderr(&out), "--wake go -p");
    let words: Vec<&str> = with_its_event.iter().map(String::as_str).collect();
    let out = home.haest(&words, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{words:?}: {}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("went on again"));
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
        let args = [extra, &["--durable", "-w", "real", "-p", "-m", "local:m"]].concat();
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

/// `--wake` on a conversation whose turns are not durable says it needs
/// `--durable`, asking something or not, and runs no turn.
#[test]
fn wake_without_durable_says_it_needs_durable_and_runs_nothing() {
    let home = Home::new("waits-wake-plain");
    let model = FakeModel::new([Reply::Text("first".into())]);
    home.serve(&model);
    let out = home.haest(&["-w", "real", "-p", "hi", "-m", "local:m"], &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let id = session_id(&home);
    let wake = [
        "--resume", &id, "--wake", "go", "-w", "real", "-m", "local:m",
    ];
    for asked in [&["-p"][..], &["-p", "again"][..]] {
        let out = home.haest(&[&wake[..], asked].concat(), &[LOCAL_KEY]);
        assert_eq!(out.status.code(), Some(2), "{asked:?}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("--durable"),
            "{asked:?}: {}",
            stderr(&out)
        );
    }
    assert_eq!(model.requests().len(), 1, "no turn ran after the first");
}

/// A resume after the wait's time says once that the wait is over.
#[test]
fn a_resume_says_once_that_the_wait_is_over() {
    let home = Home::new("waits-over-once");
    let model = FakeModel::new([
        wait(json!({"seconds": 1, "reason": "a moment"})),
        Reply::Text("went on".into()),
    ]);
    home.serve(&model);
    let args = ["--durable", "-w", "real", "-p", "wait", "-m", "local:m"];
    let out = home.haest(&args, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    std::thread::sleep(Duration::from_millis(1200));
    let id = session_id(&home);
    let resume = [
        "--resume",
        &id,
        "--durable",
        "-w",
        "real",
        "-p",
        "-m",
        "local:m",
    ];
    let out = home.haest(&resume, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = stderr(&out);
    assert_eq!(said.matches("wait is over").count(), 1, "{said}");
}

/// `--wake` sent to a wait its event woke already, whose turn has not gone
/// on (the process stopped between the two): the turn is due, so it goes
/// on with what woke it, as if the event had just come.
#[test]
fn a_wake_to_a_wait_woken_already_goes_on_with_it() {
    let home = Home::new("waits-woken-again");
    let model = FakeModel::new([
        wait(json!({"event": "go", "reason": "the go"})),
        Reply::Text("went on".into()),
        Reply::Text("went on after all".into()),
    ]);
    home.serve(&model);
    let args = ["--durable", "-w", "real", "-p", "wait", "-m", "local:m"];
    let out = home.haest(&args, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(75), "{}", stderr(&out));
    let (id, file) = (session_id(&home), home.sessions()[0].clone());
    let waiting = std::fs::read_to_string(&file).unwrap();
    let wake = [
        "--resume",
        &id,
        "--durable",
        "-w",
        "real",
        "--wake",
        "go",
        "-p",
        "-m",
        "local:m",
    ];
    let out = home.haest(&wake, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // The file as it was once the event was recorded, before the turn went on.
    let after = std::fs::read_to_string(&file).unwrap();
    let woken = after[waiting.len()..]
        .lines()
        .find(|l| l.contains("\"tool_state\""));
    std::fs::write(&file, format!("{waiting}{}\n", woken.unwrap())).unwrap();

    let out = home.haest(&wake, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("went on after all"));
}

/// `haest ctl wake` while the turn still runs (before its Wait call): it
/// is refused at once with exit code 75 (send it again later), and is
/// never delivered after the turn; sent once the turn waits, it is taken.
#[test]
fn ctl_wake_while_the_turn_runs_is_refused_at_once_and_taken_once_it_waits() {
    let home = Home::new("waits-ctl-busy");
    let dir = ControlDir::new("wbusy");
    let model = FakeModel::new([
        bash("sleep 3"),
        wait(json!({"event": "go", "reason": "the go"})),
        Reply::Text("it went on".into()),
    ]);
    home.serve(&model);
    let flag = dir.flag();
    let socket = ["--control-socket", "command", flag.as_str()];
    let tools = [
        "--approvals=false",
        "--workspace",
        "real",
        "--tools",
        "bash",
    ];
    let mut parent = Parent::start(&home, &[&["--durable"], &tools[..], &socket[..]].concat());
    parent.turn("t1", "deploy, then wait for go");
    let sid = dir.sid();
    let wake = |payload: &str| {
        let started = std::time::Instant::now();
        let out = ctl(&home, &dir, &["wake", &sid[..8], "go", payload]);
        (out, started.elapsed())
    };
    let (early, took) = wake("{\"try\":1}");
    let retry_later = Some(75);
    assert_eq!(early.status.code(), retry_later, "{}", stderr(&early));
    assert!(
        took < Duration::from_secs(2),
        "at once, not after the turn: {took:?}"
    );

    let frames = parent.reply("t1");
    let end = frames.iter().rev().find(|f| ty(f) == "turn_end").cloned();
    assert_eq!(end.unwrap()["stopReason"], "waiting");
    let (taken, _) = wake("{\"try\":2}");
    assert_eq!(taken.status.code(), Some(0), "{}", stderr(&taken));
    let went = parent.until(|f| ty(f) == "turn_end");
    assert!(went.iter().any(|f| f.to_string().contains("it went on")));
    let sent = model.requests();
    assert_eq!(sent.len(), 3, "the early event reached nothing");
    let last = sent[2]["messages"].as_array().unwrap().last().cloned();
    let read = last.unwrap()["content"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        read.contains(r#""try":2"#) && !read.contains(r#""try":1"#),
        "{read}"
    );
    let _ = parent.finish();
}

/// What [`a_wait_ends_under_the_prompt`] runs: the terminal, the model,
/// haest, and its home (the session file in it).
type WaitAtThePrompt = (support::pty::Pty, FakeModel, support::reaped::Reaped, Home);

/// The REPL at its prompt with a turn that waits a second, its time coming
/// while the prompt is up; `wake_on_arrival` as `wake` says.
fn a_wait_ends_under_the_prompt(name: &str, wake: &str) -> WaitAtThePrompt {
    use support::{
        pty::Pty,
        reaped::Reaped,
        session::{Seat, on_terminal},
    };

    let home = Home::new(name);
    let model = FakeModel::new([
        wait(json!({"seconds": 1, "reason": "a moment"})),
        Reply::Text("it went on".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut cmd = home.command(&["--durable", "-w", "real", "-m", "local:m", "--ui", "line"]);
    cmd.env("HAEST_WAKE_ON_ARRIVAL", wake);
    on_terminal(&mut cmd, &end, Seat::Detached);
    let child = Reaped(cmd.spawn().unwrap());
    let ready = pty.wait_for(Duration::from_secs(20), |s| s.contains("/help"));
    assert!(ready, "{}", pty.screen());
    pty.type_keys("wait a moment\n");
    let asked = pty.wait_for(Duration::from_secs(20), |_| model.requests().len() == 1);
    assert!(asked, "{}", pty.screen());
    (pty, model, child, home)
}

/// With `wake_on_arrival = off` the REPL holds the conversation while its
/// prompt is up: when the time of a turn that waits comes, it goes on once
/// Enter is pressed, not before.
#[test]
fn with_wake_on_arrival_off_the_repl_goes_on_with_a_wait_that_is_over_at_enter() {
    let (mut pty, model, child, _home) = a_wait_ends_under_the_prompt("waits-repl-off", "off");
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(model.requests().len(), 1, "not before Enter");
    pty.type_keys("\n");
    let went = pty.wait_for(Duration::from_secs(20), |s| s.contains("it went on"));
    drop(child);
    assert!(went, "{}", pty.screen());
}

/// By default (`wake_on_arrival = auto`, PLAN D93) the prompt gives way
/// when the time of a turn that waits comes: it goes on with no key.
#[test]
fn the_repl_goes_on_by_itself_with_a_wait_that_is_over() {
    let (pty, _model, child, _home) = a_wait_ends_under_the_prompt("waits-repl", "auto");
    let went = pty.wait_for(Duration::from_secs(20), |s| s.contains("it went on"));
    drop(child);
    assert!(went, "no key was pressed:\n{}", pty.screen());
}
