//! The `haest` binary on a terminal: what a human types and sees when it
//! asks for approval.

mod support;

use std::{
    fs::File,
    os::fd::OwnedFd,
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

use serde_json::json;
use support::{
    ControlDir, FakeModel, Home, Reply, bash,
    pty::Pty,
    reaped::Reaped,
    session::{Seat, on_terminal},
};

/// How the question ends, right where the answer goes.
const ASKED: &str = "[y]es / [a]lways / [N]o: ";

/// A project whose neighbour `victim` the model wants gone: it waits 2 s
/// (`sleep 2`, which needs no approval), then asks to run
/// `rm -rf ../victim`, then says it is done.
fn victim_run(name: &str) -> (Home, FakeModel, PathBuf) {
    let home = Home::new(name);
    let victim = home.0.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("keep.txt"), "x").unwrap();
    let model = FakeModel::new([
        bash("sleep 2"),
        bash("rm -rf ../victim"),
        Reply::Text("done".into()),
    ]);
    home.serve(&model);
    (home, model, victim)
}

/// `haest -p` with its prompt: one answer, then exit.
const PRINT: [&str; 2] = ["-p", "clean up"];

/// `haest` with `args` (say [`PRINT`]) in the real workspace, its stdin,
/// stdout and stderr on the terminal `pty_end` (set one elsewhere before it
/// is spawned).
fn haest_on(home: &Home, args: &[&str], pty_end: &OwnedFd) -> Command {
    let model = ["-m", "local:m", "--workspace", "real", "--tools", "bash"];
    let mut cmd = home.command(&[&model, args].concat());
    on_terminal(&mut cmd, pty_end, Seat::Detached);
    cmd
}

/// Waits up to 30 s for `child` to exit; while it runs, Enter is pressed
/// every half second (a human who means No). Enter is pressed again because
/// one typed in the instant the question is drawn may be dropped with what
/// was typed before it.
fn enter_until_exit(child: &mut Child, pty: &mut Pty) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            panic!("haest still runs 30 s later:\n{}", pty.screen());
        }
        pty.type_keys("\n");
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Keys typed before the question is drawn, then Enter once it is, answer
/// it only as that Enter: No.
fn typed_ahead_is_not_the_answer(name: &str, typed: &str) {
    let (home, _model, victim) = victim_run(name);
    let (mut pty, end) = Pty::open();
    let mut child = Reaped(haest_on(&home, &PRINT, &end).spawn().unwrap());
    // At the model's own text, say, or at an ask given up before this one.
    pty.type_keys(typed);
    let asked = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(asked, "never asked:\n{}", pty.screen());
    enter_until_exit(&mut child, &mut pty);
    assert!(
        victim.exists(),
        "{typed:?}, typed before the question was drawn, answered it: ../victim is gone\n{}",
        pty.screen()
    );
}

/// A whole line typed before the question exists (at a question the model's
/// text drew) does not answer the real one.
#[test]
fn a_line_typed_before_the_question_does_not_answer_it() {
    typed_ahead_is_not_the_answer("typed-line", "y\n");
}

/// A key typed before the question exists (at an ask that was then given
/// up), and Enter once the real one shows, is an empty answer: No.
#[test]
fn a_key_typed_before_the_question_does_not_answer_it() {
    typed_ahead_is_not_the_answer("typed-key", "y");
}

/// A line typed the moment the question shows, before anyone could have
/// read it (keys on their way to the prompt it came up over), does not
/// answer it: what was typed is dropped a moment after it is drawn
/// (`ask::GRACE`), and Enter once that is done is No.
#[test]
fn a_line_typed_as_the_question_shows_does_not_answer_it() {
    let (home, _model, victim) = victim_run("typed-as-shown");
    let (mut pty, end) = Pty::open();
    let mut child = Reaped(haest_on(&home, &PRINT, &end).spawn().unwrap());
    let flushed = pty.flushes();
    let asked = pty.wait_for(Duration::from_secs(30), |s| s.contains(ASKED));
    assert!(asked, "never asked:\n{}", pty.screen());
    pty.type_keys("y\n");
    let dropped = pty.wait_for_flushes(Duration::from_secs(30), flushed + 1);
    assert!(dropped, "nothing typed was dropped:\n{}", pty.screen());
    enter_until_exit(&mut child, &mut pty);
    assert!(
        victim.exists(),
        "a y typed as the question showed answered it: ../victim is gone\n{}",
        pty.screen()
    );
}

/// With stderr in a file (`2>log`, `2>/dev/null`) a question there would be
/// asked where nobody sees it: haest refuses the command at once, and the
/// file says why.
#[test]
fn with_stderr_in_a_file_an_approval_is_refused_at_once() {
    let (home, _model, victim) = victim_run("stderr-file");
    let log = home.0.join("err.log");
    let (pty, end) = Pty::open();
    let mut child = Reaped(
        haest_on(&home, &PRINT, &end)
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let waits = !child.exits(Duration::from_secs(20));
    let _ = child.kill();
    let err = std::fs::read_to_string(&log).unwrap();
    let rows: Vec<&str> = err.lines().collect();
    assert!(
        !waits,
        "haest still waits 20 s later; err.log ends:\n{}\nthe terminal:\n{}",
        rows[rows.len().saturating_sub(3)..].join("\n"),
        pty.screen()
    );
    assert!(victim.exists(), "../victim is gone");
    assert!(!err.contains(ASKED), "asked into the file: {err}");
    assert!(err.contains("stderr"), "the file does not say why: {err}");
}

/// With --json the question is a line on stdout: stderr in a file does not
/// keep haest from asking there.
#[test]
fn with_json_the_question_on_stdout_is_asked_though_stderr_is_a_file() {
    let (home, _model, victim) = victim_run("json-stderr-file");
    let (mut pty, end) = Pty::open();
    let mut child = Reaped(
        haest_on(&home, &[&PRINT[..], &["--json"]].concat(), &end)
            .stderr(File::create(home.0.join("err.log")).unwrap())
            .spawn()
            .unwrap(),
    );
    let asked = pty.wait_for(Duration::from_secs(30), |s| s.contains(r#""type":"ask""#));
    assert!(asked, "never asked:\n{}", pty.screen());
    enter_until_exit(&mut child, &mut pty);
    assert!(victim.exists(), "../victim is gone:\n{}", pty.screen());
}

/// With --json and stdout in a file (`> out.jsonl`) the question would be a
/// line nobody sees: haest refuses the command at once, says why on stderr,
/// and the stream in the file says it too.
#[test]
fn with_json_and_stdout_in_a_file_an_approval_is_refused_at_once() {
    let (home, _model, victim) = victim_run("json-stdout-file");
    let out = home.0.join("out.jsonl");
    let (pty, end) = Pty::open();
    let mut child = Reaped(
        haest_on(&home, &[&PRINT[..], &["--json"]].concat(), &end)
            .stdout(File::create(&out).unwrap())
            .spawn()
            .unwrap(),
    );
    let waits = !child.exits(Duration::from_secs(20));
    let _ = child.kill();
    let lines = std::fs::read_to_string(&out).unwrap();
    let last = lines.lines().last().unwrap_or_default();
    assert!(
        !waits,
        "haest still waits 20 s later; out.jsonl ends with {last}\nthe terminal:\n{}",
        pty.screen()
    );
    assert!(victim.exists(), "../victim is gone");
    assert!(!lines.contains(r#""type":"ask""#), "asked into the file");
    let refused = |line: &&str| line.contains(r#""type":"notice""#) && line.contains("stdout");
    assert!(
        lines.lines().any(|l| refused(&l)),
        "the file does not say why: {lines}"
    );
    // Said before haest exited; the terminal may not have shown it yet.
    let said = |s: &str| s.contains("Denied") && s.contains("stdout");
    assert!(
        pty.wait_for(Duration::from_secs(10), said),
        "{}",
        pty.screen()
    );
}

/// At the REPL prompt, while a background job's end waits to be taken
/// (`wake_on_arrival = off`: it waits for Enter), one Ctrl+D quits nothing
/// and runs nothing: haest says what quitting would drop. The second quits,
/// the waiting turn still not run (it would call the model, and run `touch
/// RAN` in the project).
#[test]
fn ctrl_d_at_the_prompt_never_runs_the_turn_that_waits() {
    let home = Home::new("ctrl-d-waits");
    let ran = home.0.join("w/RAN");
    let job = json!({"command": "sleep 2", "description": "wait", "run_in_background": true});
    let model = FakeModel::new([
        Reply::Tool("Bash".into(), job),
        Reply::Text("started a job".into()),
        bash("touch RAN"),
        Reply::Text("ran a turn on quit".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut child = Reaped(
        haest_on(&home, &["start a job"], &end)
            .env("HAEST_WAKE_ON_ARRIVAL", "off")
            .spawn()
            .unwrap(),
    );
    let waits = |s: &str| s.contains("haest takes it when you press Enter.");
    let arrived = pty.wait_for(Duration::from_secs(30), waits);
    assert!(arrived, "the job's end never waited:\n{}", pty.screen());
    // The prompt opens after that line: a margin for the line editor to take
    // the terminal (raw mode, bracketed paste on) before the key.
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("\x04");
    let warned = |s: &str| s.contains("have not run yet");
    pty.wait_for(Duration::from_secs(10), |s| warned(s) || ran.exists());
    assert!(!ran.exists(), "one Ctrl+D ran the turn:\n{}", pty.screen());
    assert!(warned(&pty.screen()), "no warning:\n{}", pty.screen());
    // The prompt again, below the warning.
    let prompt = |s: &str| {
        s.find("have not run yet")
            .is_some_and(|at| s[at..].contains("❯ "))
    };
    assert!(
        pty.wait_for(Duration::from_secs(10), prompt),
        "{}",
        pty.screen()
    );
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("\x04");
    let quit = child.exits(Duration::from_secs(20));
    let _ = child.kill();
    assert!(quit, "a second Ctrl+D did not quit:\n{}", pty.screen());
    assert!(!ran.exists(), "quitting ran the turn:\n{}", pty.screen());
}

/// At the REPL prompt, while another program's input waits to be taken
/// (`wake_on_arrival = off`: it waits for Enter), one Ctrl+D quits nothing:
/// haest says what quitting would drop, as for a background job's end
/// (T44). The second quits, that input never run, and the program that
/// sent it is let go.
#[test]
fn ctrl_d_at_the_prompt_is_warned_of_a_peers_input_that_waits() {
    let home = Home::new("ctrl-d-peer");
    let control = ControlDir::new("ctrl-d-peer");
    let model = FakeModel::new([
        Reply::Text("Started it.".into()),
        Reply::Text("ran the peer's turn on quit".into()),
    ]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let flag = control.flag();
    let socket = ["--control-socket", "command", flag.as_str()];
    let args = [&socket[..], &["--ui", "line", "start it"]].concat();
    let mut child = Reaped(
        haest_on(&home, &args, &end)
            .env("HAEST_WAKE_ON_ARRIVAL", "off")
            .spawn()
            .unwrap(),
    );
    // The line editor's prompt is open below `after`: it turned bracketed
    // paste on there.
    let reads = |pty: &Pty, after: &str| {
        let open = |s: &str| {
            s.rfind(after)
                .is_some_and(|at| s[at..].contains("\x1b[?2004h"))
        };
        pty.wait_for(Duration::from_secs(30), open)
    };
    assert!(reads(&pty, "Started it."), "no prompt:\n{}", pty.screen());
    let send = [
        "ctl",
        "send",
        &control.sid(),
        "a peer says hello",
        flag.as_str(),
    ];
    let mut peer = Reaped(home.command(&send).spawn().unwrap());
    let waits = |s: &str| s.contains("Input from another program waits");
    let queued = pty.wait_for(Duration::from_secs(30), waits);
    assert!(queued, "the peer's input never waited:\n{}", pty.screen());
    pty.type_keys("\x04");
    let warned = |s: &str| s.contains("1 message(s) for haest have not run yet");
    let held = pty.wait_for(Duration::from_secs(10), warned);
    assert!(held, "one Ctrl+D quit with no warning:\n{}", pty.screen());
    assert!(
        reads(&pty, "have not run yet"),
        "no prompt below the warning:\n{}",
        pty.screen()
    );
    pty.type_keys("\x04");
    let quit = child.exits(Duration::from_secs(20));
    assert!(quit, "a second Ctrl+D did not quit:\n{}", pty.screen());
    assert_eq!(model.requests().len(), 1, "a turn ran:\n{}", pty.screen());
    assert!(
        peer.exits(Duration::from_secs(20)),
        "the sender still waits"
    );
}
