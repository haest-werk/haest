//! The `haest` binary tells its terminal what it is doing (OSC 7501, and
//! OSC 9;4 where it is drawn): what a terminal reads on stderr through a
//! turn, and on each way out.

#[path = "term_status/gating.rs"]
mod gating;
#[path = "term_status/running.rs"]
mod running;
mod support;

use std::{fs::File, time::Duration};

use running::{Files, Running, haest_on, served};
use support::{
    Home, Reply, bash,
    osc::{bars, msgs, reports, states},
    pty::Pty,
};

/// A terminal that draws the bar too.
const GHOSTTY: [(&str, &str); 3] = [
    ("TERM", "xterm-ghostty"),
    ("TERM_PROGRAM", "ghostty"),
    ("TERM_PROGRAM_VERSION", "1.2.3"),
];

/// tmux 3.8's pane `%12`.
const TMUX: [(&str, &str); 5] = [
    ("TERM", "tmux-256color"),
    ("TMUX", "/tmp/tmux-501/default,4242,0"),
    ("TMUX_PANE", "%12"),
    ("TERM_PROGRAM", "tmux"),
    ("TERM_PROGRAM_VERSION", "3.8"),
];

/// `haest -p hi` at the terminal `vars` describe, answered `hello`, its
/// stdout into a file: its exit code and the whole screen.
fn print_mode(name: &str, vars: &[(&str, &str)]) -> (Option<i32>, String, Home) {
    let (home, _model) = served(name, [Reply::Text("hello".into())]);
    let (pty, end) = Pty::open();
    let out = File::create(home.0.join("out.txt")).unwrap();
    let files = Files {
        out: Some(out),
        ..Files::default()
    };
    let mut haest = haest_on(&home, &["-p", "hi"], end, vars, files);
    let code = haest.code_within(Duration::from_secs(30));
    let whole = pty.wait_for(Duration::from_secs(5), |_| pty.closed());
    assert!(whole, "the terminal is still open:\n{}", pty.screen());
    (code, pty.screen(), home)
}

/// `haest -p` at a terminal: `working` while the turn runs and `done` when
/// it answered, the last thing it reports: the terminal keeps a `done` past
/// the exit. Reports go to stderr only, and the bar is up for the turn.
#[test]
fn print_mode_reports_working_then_done_and_leaves_it() {
    let (code, screen, home) = print_mode("ts-print", &GHOSTTY);
    assert_eq!(code, Some(0), "{screen}");
    let seen = states(&screen);
    assert_eq!(
        seen.first().map(String::as_str),
        Some("working"),
        "{seen:?}"
    );
    let last_working = seen.iter().rposition(|s| s == "working").unwrap();
    assert_eq!(seen[last_working + 1..], ["done"], "{seen:?}");
    let bars = bars(&screen);
    assert_eq!(bars.first().map(String::as_str), Some("3"), "{bars:?}");
    assert_eq!(bars.last().map(String::as_str), Some("0"), "{bars:?}");
    let stdout = std::fs::read_to_string(home.0.join("out.txt")).unwrap();
    assert_eq!(stdout.trim_end(), "hello", "stdout is the answer alone");
}

/// The REPL: an approval is `blocked:permission` while it waits, the turn
/// works on once it is answered, and Ctrl+D at the prompt clears the
/// record (the human left; nothing is left to look at). No report carries
/// the command.
#[test]
fn the_repl_reports_an_approval_and_ctrl_d_clears_it() {
    let (home, _model) = served(
        "ts-repl",
        [bash("rm -rf ../gone"), Reply::Text("removed".into())],
    );
    let gone = home.0.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let (mut pty, end) = Pty::open();
    let mut haest = haest_on(&home, &["remove it"], end, &GHOSTTY, Files::default());
    let asks = |s: &str| states(s).last().is_some_and(|l| l == "blocked:permission");
    let asked = pty.wait_for(Duration::from_secs(30), asks);
    assert!(asked, "never asked:\n{}", pty.screen());
    // Reported as it is asked, before the question drops what was typed
    // ahead: only a key typed after that drop answers it.
    let drawn = pty.wait_for_flushes(Duration::from_secs(30), 1);
    assert!(drawn, "the question never took a key:\n{}", pty.screen());
    pty.type_keys("y\n");
    // Done, and the prompt open after it: raw mode is on, so Ctrl+D is read
    // as a key.
    let prompt = |s: &str| {
        s.rfind("7501;state=done")
            .is_some_and(|at| s[at..].contains("❯ "))
    };
    let ready = pty.wait_for(Duration::from_secs(30), prompt);
    assert!(ready, "no prompt after the turn:\n{}", pty.screen());
    assert!(!gone.exists(), "the answer was not the yes typed");
    pty.type_keys("\x04");
    let code = haest.code_within(Duration::from_secs(20));
    assert_eq!(code, Some(0), "Ctrl+D did not quit:\n{}", pty.screen());
    let whole = pty.wait_for(Duration::from_secs(5), |_| pty.closed());
    assert!(whole, "the terminal is still open");
    let screen = pty.screen();
    let seen = states(&screen);
    let blocked = seen.iter().position(|s| s == "blocked:permission").unwrap();
    assert_eq!(seen[blocked + 1], "working", "{seen:?}");
    assert_eq!(seen[seen.len() - 2..], ["done", "clear"], "{seen:?}");
    let asked = reports(&screen)[blocked].msg();
    let one_line = |m: &String| !m.is_empty() && !m.chars().any(char::is_control);
    assert!(asked.as_ref().is_some_and(one_line), "{asked:?}");
    let said = msgs(&screen);
    assert!(
        !said
            .iter()
            .any(|m| m.contains("rm -rf") || m.contains("gone")),
        "the command in a report: {said:?}"
    );
}

/// A turn running `sleep 5` at the terminal `vars` describe, once the call
/// runs.
fn sleeping(name: &str, vars: &[(&str, &str)]) -> (Home, Pty, Running) {
    let (home, _model) = served(name, [bash("sleep 5"), Reply::Text("slept".into())]);
    let (pty, end) = Pty::open();
    let out = File::create(home.0.join("out.txt")).unwrap();
    let files = Files {
        out: Some(out),
        ..Files::default()
    };
    let haest = haest_on(&home, &["-p", "sleep"], end, vars, files);
    let ran = pty.wait_for(Duration::from_secs(30), |_| haest.runs("sleep 5"));
    assert!(ran, "the call never ran:\n{}", pty.screen());
    (home, pty, haest)
}

/// Ctrl+C stops the turn (`idle`: the human interrupted it), and haest
/// exits with the record cleared, a second Ctrl+C or not.
#[test]
fn ctrl_c_reports_idle_and_leaves_the_record_cleared() {
    let (_home, pty, mut haest) = sleeping("ts-ctrl-c", &GHOSTTY);
    haest.signal(libc::SIGINT);
    let code = haest.code_within(Duration::from_secs(5)).or_else(|| {
        haest.signal(libc::SIGINT);
        haest.code_within(Duration::from_secs(15))
    });
    assert_eq!(code, Some(130), "{}", pty.screen());
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "clear")
    });
    let seen = states(&pty.screen());
    assert_eq!(seen[seen.len() - 2..], ["idle", "clear"], "{seen:?}");
}

/// What `hold.sh` runs: a process that leaves the tool's group, says so
/// (the file `held`) and holds its output 4 s, which the stop's kill never
/// reaches, so the stopped call waits for its output a while; then a long
/// sleep.
const HOLD: &str =
    "perl -e 'use POSIX qw(setsid); setsid(); open(F, \">held\"); close(F); sleep 4' &\nsleep 30\n";

/// After the first Ctrl+C the turn may take its time to stop (here a call
/// whose output is held): meanwhile the spinner's line says a second
/// Ctrl+C quits, where it said what stops the turn.
#[test]
fn after_the_first_ctrl_c_the_spinner_says_a_second_quits() {
    let script = [bash("sh hold.sh"), Reply::Text("held".into())];
    let (home, _model) = served("ts-quit-key", script);
    std::fs::write(home.0.join("w/hold.sh"), HOLD).unwrap();
    let (pty, end) = Pty::open();
    let out = File::create(home.0.join("out.txt")).unwrap();
    let files = Files {
        out: Some(out),
        ..Files::default()
    };
    let mut haest = haest_on(&home, &["-p", "hold"], end, &GHOSTTY, files);
    let (stop, held) = ("hold.sh 0s · Ctrl+C to stop", home.0.join("w/held"));
    let holds = pty.wait_for(Duration::from_secs(30), |s| {
        s.contains(stop) && held.exists()
    });
    assert!(holds, "{:?}", pty.screen());
    let since = pty.screen().len();
    haest.signal(libc::SIGINT);
    let quit = "· Ctrl+C again to quit";
    let said = pty.wait_for(Duration::from_secs(5), |s| s[since..].contains(quit));
    assert!(said, "{:?}", &pty.screen()[since..]);
    let code = haest.code_within(Duration::from_secs(15));
    assert!(code.is_some(), "still running:\n{:?}", pty.screen());
}

/// SIGTERM ends haest with the record cleared: under tmux the terminal
/// outside never sees haest exit, so a `working` left behind would stay.
#[test]
fn sigterm_leaves_the_record_cleared() {
    let (_home, pty, mut haest) = sleeping("ts-sigterm", &GHOSTTY);
    haest.signal(libc::SIGTERM);
    let exited = haest.exited_within(Duration::from_secs(15));
    assert!(exited.is_some(), "still running 15 s after SIGTERM");
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "clear")
    });
    let seen = states(&pty.screen());
    assert_eq!(seen.last().map(String::as_str), Some("clear"), "{seen:?}");
}

/// Under tmux every report goes through its passthrough (tmux drops OSC
/// 7501) as the pane's own record, `id=tmux.12`; no bar goes.
#[test]
fn under_tmux_reports_pass_through_as_the_panes_record() {
    let (code, screen, _home) = print_mode("ts-tmux", &TMUX);
    assert_eq!(code, Some(0), "{screen}");
    let seen = reports(&screen);
    assert!(seen.len() >= 3, "{seen:?}");
    for report in &seen {
        assert!(report.wrapped, "tmux drops a raw report: {report:?}");
        assert_eq!(report.get("id"), Some("tmux.12"), "{report:?}");
        assert_eq!(report.get("app"), Some("haest"), "{report:?}");
    }
    assert_eq!(bars(&screen), Vec::<String>::new(), "a bar under tmux");
}
