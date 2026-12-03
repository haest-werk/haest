//! The `haest` binary tells its terminal what it is doing (OSC 7501, and
//! OSC 9;4 where it is drawn): what a terminal reads on stderr through a
//! turn, and on each way out.

mod support;

use std::{
    fs::File,
    os::fd::OwnedFd,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use support::{FakeModel, Home, LOCAL_KEY, Reply, bash, pty::Pty};

/// A terminal that draws the bar too.
const GHOSTTY: [(&str, &str); 3] = [
    ("TERM", "xterm-ghostty"),
    ("TERM_PROGRAM", "ghostty"),
    ("TERM_PROGRAM_VERSION", "1.2.3"),
];

/// tmux 3.8's pane `%12`, which takes the bar raw.
const TMUX: [(&str, &str); 5] = [
    ("TERM", "tmux-256color"),
    ("TMUX", "/tmp/tmux-501/default,4242,0"),
    ("TMUX_PANE", "%12"),
    ("TERM_PROGRAM", "tmux"),
    ("TERM_PROGRAM_VERSION", "3.8"),
];

/// A haest the test started: killed with the tools it runs (each in a
/// process group of its own) and reaped, however the test ends.
struct Running {
    child: Child,
    /// Its tools when it was last signalled: a haest a signal killed leaves
    /// them to run on, no longer its children.
    tools: Vec<i32>,
}

impl Drop for Running {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.tools.extend(children(self.child.id()));
        }
        for &tool in &self.tools {
            signal(-tool, libc::SIGKILL);
            signal(tool, libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    /// Waits up to `timeout` for it to exit: how it did, or None while it
    /// still runs.
    fn exited_within(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn signal(&mut self, sig: i32) {
        self.tools.extend(children(self.child.id()));
        assert!(signal(i32::try_from(self.child.id()).unwrap(), sig));
    }
}

/// The processes whose parent is `pid` (none where `pgrep` is missing).
fn children(pid: u32) -> Vec<i32> {
    let out = Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// `sig` to `pid` (a negative one: its process group): true when delivered.
#[expect(unsafe_code, reason = "std has no kill(2) but SIGKILL to a child")]
fn signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill takes two integers and touches no memory.
    unsafe { libc::kill(pid, sig) == 0 }
}

/// `haest -m local:m <args>` in the real workspace with bash, its stdin and
/// stderr on the terminal `end`, stdout into `out` (None: the terminal
/// too), with `vars`.
fn haest_on(
    home: &Home,
    args: &[&str],
    end: &OwnedFd,
    out: Option<File>,
    vars: &[(&str, &str)],
) -> Running {
    let model = ["-m", "local:m", "--workspace", "real", "--tools", "bash"];
    let on_the_terminal = || Stdio::from(end.try_clone().unwrap());
    let mut cmd = home.command(&[&model, args].concat());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .envs(vars.iter().copied())
        .stdin(on_the_terminal())
        .stderr(on_the_terminal())
        .stdout(out.map_or_else(on_the_terminal, Stdio::from));
    let child = cmd.spawn().unwrap();
    Running {
        child,
        tools: Vec::new(),
    }
}

/// One OSC as the terminal reads it: whether it came through tmux's
/// passthrough, and its body (between `ESC ]` and ST or BEL).
type Osc = (bool, String);

/// Every OSC in `bytes`, in order; a passthrough's content is read the
/// same way, its doubled ESCs single again.
fn oscs(bytes: &str) -> Vec<Osc> {
    const DCS: &str = "\x1bPtmux;";
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.find('\x1b') {
        rest = &rest[at..];
        if let Some(inner) = rest.strip_prefix(DCS) {
            let raw = inner.as_bytes();
            let mut end = 0;
            while end < raw.len() && !(raw[end] == 0x1b && raw.get(end + 1) == Some(&b'\\')) {
                end += if raw[end] == 0x1b { 2 } else { 1 };
            }
            let end = end.min(raw.len());
            let content = inner[..end].replace("\x1b\x1b", "\x1b");
            found.extend(oscs(&content).into_iter().map(|(_, osc)| (true, osc)));
            rest = &inner[(end + 2).min(inner.len())..];
        } else if let Some(body) = rest.strip_prefix("\x1b]") {
            let end = [body.find("\x1b\\"), body.find('\x07')]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(body.len());
            found.push((false, body[..end].to_owned()));
            rest = &body[end..];
        } else {
            rest = &rest[1..];
        }
    }
    found
}

/// An OSC 7501 report: its pairs, `msg` decoded.
#[derive(Debug)]
struct Report {
    wrapped: bool,
    pairs: Vec<(String, String)>,
}

impl Report {
    fn get(&self, key: &str) -> Option<&str> {
        let pair = self.pairs.iter().find(|(k, _)| k == key);
        pair.map(|(_, v)| v.as_str())
    }

    /// `state`, with `:kind` when it has one.
    fn state(&self) -> String {
        let state = self.get("state").unwrap_or_default().to_owned();
        self.get("kind")
            .map_or(state.clone(), |k| format!("{state}:{k}"))
    }

    fn msg(&self) -> Option<String> {
        let decoded = STANDARD.decode(self.get("msg")?).expect("msg is base64");
        Some(String::from_utf8(decoded).expect("msg is UTF-8"))
    }
}

fn reports(bytes: &str) -> Vec<Report> {
    let report = |(wrapped, osc): Osc| {
        let body = osc.strip_prefix("7501;")?;
        let pairs = body.split(':').filter_map(|p| p.split_once('='));
        let pairs = pairs.map(|(k, v)| (k.to_owned(), v.to_owned())).collect();
        Some(Report { wrapped, pairs })
    };
    oscs(bytes).into_iter().filter_map(report).collect()
}

fn states(bytes: &str) -> Vec<String> {
    reports(bytes).iter().map(Report::state).collect()
}

/// A home whose model answers from `script`.
fn served(name: &str, script: impl IntoIterator<Item = Reply>) -> (Home, FakeModel) {
    let home = Home::new(name);
    let model = FakeModel::new(script);
    home.serve(&model);
    (home, model)
}

/// `haest -p` at a terminal: `working` while the turn runs, `done` when it
/// answered, and `done` again as the last thing before it exits (the
/// terminal keeps a `done` past the exit; under tmux it never sees one).
/// Reports go to stderr only, and the bar is up for the turn.
#[test]
fn print_mode_reports_working_then_done_and_done_again_on_exit() {
    let (home, _model) = served("ts-print", [Reply::Text("hello".into())]);
    let (pty, end) = Pty::open();
    let out = home.0.join("out.txt");
    let file = File::create(&out).unwrap();
    let mut haest = haest_on(&home, &["-p", "hi"], &end, Some(file), &GHOSTTY);
    let code = haest
        .exited_within(Duration::from_secs(30))
        .and_then(|s| s.code());
    assert_eq!(code, Some(0), "{}", pty.screen());
    // Everything the terminal shows of it has arrived once it exited.
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "done")
    });
    let screen = pty.screen();
    let seen = states(&screen);
    assert_eq!(
        seen.first().map(String::as_str),
        Some("working"),
        "{seen:?}"
    );
    let last_working = seen.iter().rposition(|s| s == "working").unwrap();
    assert_eq!(seen[last_working + 1..], ["done", "done"], "{seen:?}");
    let bars: Vec<String> = oscs(&screen)
        .into_iter()
        .filter_map(|(_, o)| o.strip_prefix("9;4;").map(str::to_owned))
        .collect();
    assert!(bars.first().is_some_and(|b| b.starts_with('3')), "{bars:?}");
    assert!(bars.last().is_some_and(|b| b.starts_with('0')), "{bars:?}");
    let stdout = std::fs::read_to_string(&out).unwrap();
    assert_eq!(stdout.trim_end(), "hello", "stdout is the answer alone");
}

/// The REPL: an approval is `blocked:permission` while it waits, the turn
/// works on once it is answered, and Ctrl+D at the prompt clears the
/// record (the human left; nothing is left to look at).
#[test]
fn the_repl_reports_an_approval_and_ctrl_d_clears_it() {
    let (home, _model) = served(
        "ts-repl",
        [bash("rm -rf ../gone"), Reply::Text("removed".into())],
    );
    let gone = home.0.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let (mut pty, end) = Pty::open();
    let mut haest = haest_on(&home, &["remove it"], &end, None, &GHOSTTY);
    let asks = |s: &str| states(s).last().is_some_and(|l| l == "blocked:permission");
    let asked = pty.wait_for(Duration::from_secs(30), asks);
    assert!(asked, "never asked:\n{}", pty.screen());
    pty.type_keys("y\n");
    // Done, and the prompt drawn after it.
    let prompt = |s: &str| {
        s.rfind("state=done")
            .is_some_and(|at| s[at..].contains("> "))
    };
    let ready = pty.wait_for(Duration::from_secs(30), prompt);
    assert!(ready, "no prompt after the turn:\n{}", pty.screen());
    assert!(!gone.exists(), "the answer was not the yes typed");
    // Past the prompt's own start (it asks the terminal where its cursor is).
    std::thread::sleep(Duration::from_millis(300));
    pty.type_keys("\x04");
    let code = haest
        .exited_within(Duration::from_secs(20))
        .and_then(|s| s.code());
    assert_eq!(code, Some(0), "Ctrl+D did not quit:\n{}", pty.screen());
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "clear")
    });
    let screen = pty.screen();
    let seen = states(&screen);
    let blocked = seen.iter().position(|s| s == "blocked:permission").unwrap();
    assert_eq!(seen[blocked + 1], "working", "{seen:?}");
    assert_eq!(seen[seen.len() - 2..], ["done", "clear"], "{seen:?}");
    let asked = reports(&screen)[blocked].msg();
    let one_line = |m: &String| !m.is_empty() && !m.chars().any(char::is_control);
    assert!(
        asked.as_ref().is_some_and(one_line),
        "says what it asks: {asked:?}"
    );
}

/// A turn running `sleep 5`, at the terminal described by `vars`, and the
/// screen once the call runs.
fn sleeping(name: &str, vars: &[(&str, &str)]) -> (Home, Pty, Running) {
    let (home, _model) = served(name, [bash("sleep 5"), Reply::Text("slept".into())]);
    let (pty, end) = Pty::open();
    let out = File::create(home.0.join("out.txt")).unwrap();
    let haest = haest_on(&home, &["-p", "sleep"], &end, Some(out), vars);
    let runs = |s: &str| {
        let last = reports(s).pop();
        last.and_then(|r| r.msg())
            .is_some_and(|m| m.contains("sleep 5"))
    };
    let ran = pty.wait_for(Duration::from_secs(30), runs);
    assert!(ran, "the call never ran:\n{}", pty.screen());
    (home, pty, haest)
}

/// Ctrl+C stops the turn (`idle`: the human interrupted it), and haest
/// exits with the record cleared, a second Ctrl+C or not.
#[test]
fn ctrl_c_reports_idle_and_leaves_the_record_cleared() {
    let (_home, pty, mut haest) = sleeping("ts-ctrl-c", &GHOSTTY);
    haest.signal(libc::SIGINT);
    let exited = haest.exited_within(Duration::from_secs(5)).or_else(|| {
        haest.signal(libc::SIGINT);
        haest.exited_within(Duration::from_secs(15))
    });
    let code = exited.and_then(|s| s.code());
    assert_eq!(code, Some(130), "{}", pty.screen());
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "clear")
    });
    let seen = states(&pty.screen());
    assert_eq!(seen[seen.len() - 2..], ["idle", "clear"], "{seen:?}");
}

/// SIGTERM ends haest with the record cleared: under tmux the terminal
/// outside never sees haest exit, so a `working` left behind would stay.
#[test]
#[ignore = "the CLI's one signal mechanism registers this cleanup; it is not on main yet"]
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
/// 7501) as the pane's own record, `id=tmux.12`; the bar goes raw, for
/// tmux 3.7+ to read and hand on.
#[test]
fn under_tmux_reports_pass_through_as_the_panes_record() {
    let (home, _model) = served("ts-tmux", [Reply::Text("hello".into())]);
    let (pty, end) = Pty::open();
    let out = File::create(home.0.join("out.txt")).unwrap();
    let mut haest = haest_on(&home, &["-p", "hi"], &end, Some(out), &TMUX);
    let code = haest
        .exited_within(Duration::from_secs(30))
        .and_then(|s| s.code());
    assert_eq!(code, Some(0), "{}", pty.screen());
    pty.wait_for(Duration::from_secs(2), |s| {
        states(s).last().is_some_and(|l| l == "done")
    });
    let screen = pty.screen();
    let seen = reports(&screen);
    assert!(seen.len() >= 3, "{seen:?}");
    for report in &seen {
        assert!(report.wrapped, "tmux drops a raw report: {report:?}");
        assert_eq!(report.get("id"), Some("tmux.12"), "{report:?}");
        assert_eq!(report.get("app"), Some("haest"), "{report:?}");
    }
    let all = oscs(&screen);
    let bars: Vec<&Osc> = all.iter().filter(|(_, o)| o.starts_with("9;4;")).collect();
    assert!(!bars.is_empty(), "no bar for tmux 3.8");
    assert!(
        bars.iter().all(|(wrapped, _)| !wrapped),
        "a wrapped bar: {bars:?}"
    );
}
