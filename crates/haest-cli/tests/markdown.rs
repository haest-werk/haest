//! The answer at a terminal and in a file: drawn as markdown only where a
//! human reads it, the model's text byte for byte in a file.

mod support;

use std::{
    fs::File,
    process::{Command, Stdio},
    time::Duration,
};

use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Reply, ctl, pty::Pty, reaped::Reaped, stalled::Stalled,
};

/// An answer with a table, its text ending in a line break.
const ANSWER: &str = "Compared:\n\n| Sort | Worst |\n|:-----|------:|\n| Quick \x1b[2J | n² |\n| Merge | n log n |\n\nDone.\n";

/// `haest -p` with `args`, the model answering [`ANSWER`].
fn haest(name: &str, args: &[&str]) -> (Home, FakeModel, Command) {
    let home = Home::new(name);
    let model = FakeModel::new([Reply::Text(ANSWER.into())]);
    home.serve(&model);
    let mut cmd = home.command(&[&["-m", "local:m", "-p", "compare"], args].concat());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1);
    (home, model, cmd)
}

/// `haest -p ... > out.md`: the file holds the model's text byte for byte,
/// with `markdown` at its default (auto).
#[test]
fn into_a_file_the_answer_is_the_models_text_byte_for_byte() {
    let (home, _model, mut cmd) = haest("md-file", &[]);
    let out = home.0.join("out.md");
    let status = cmd
        .stdout(File::create(&out).unwrap())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), ANSWER);
}

/// The screen once `cmd` has run on a terminal of its own and shown
/// `shows` (up to 30 s).
fn on_a_terminal(mut cmd: Command, shows: &str) -> String {
    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let child = Reaped(cmd.stdout(tty()).stderr(tty()).spawn().unwrap());
    drop(end);
    let shown = pty.wait_for(Duration::from_secs(30), |s| s.contains(shows));
    drop(child);
    assert!(shown, "{}", pty.screen());
    pty.screen()
}

/// At a terminal the table is drawn: its delimiter row is gone, its cells
/// are there, and the escape in a cell is shown as its escape.
#[test]
fn at_a_terminal_the_answer_is_drawn() {
    let (_home, _model, cmd) = haest("md-tty", &[]);
    let screen = on_a_terminal(cmd, "Done.");
    assert!(!screen.contains("|:-----|"), "{screen}");
    assert!(
        screen.contains("Merge") && screen.contains("n log n"),
        "{screen}"
    );
    assert!(!screen.contains("\x1b[2J"), "{screen}");
    assert!(screen.contains(r"\u{1b}[2J"), "{screen}");
}

/// `markdown = off`: the model's text at the terminal too.
#[test]
fn with_markdown_off_a_terminal_gets_the_models_text() {
    let (_home, _model, cmd) = haest("md-off", &["--markdown", "off"]);
    let screen = on_a_terminal(cmd, "Done.");
    assert!(screen.contains("|:-----|------:|"), "{screen}");
}

/// A terminal that says it draws nothing (`TERM=dumb`) gets the model's
/// text under `auto`.
#[test]
fn a_dumb_terminal_gets_the_models_text() {
    let (_home, _model, mut cmd) = haest("md-dumb", &[]);
    cmd.env("TERM", "dumb");
    let screen = on_a_terminal(cmd, "Done.");
    assert!(screen.contains("|:-----|------:|"), "{screen}");
}

/// An answer with a code block.
const CODE: &str = "Run:\n\n```sh\necho hi\n```\n\nDone.\n";

/// The screen once `haest -p go --theme <theme>` drew [`CODE`] on a
/// terminal with its stderr in a file (`2>/dev/null`), so the terminal is
/// not queried, and with no `COLORFGBG` it says neither light nor dark.
fn drawn_with_stderr_elsewhere(theme: &str) -> String {
    let home = Home::new(&format!("md-stderr-{theme}"));
    let model = FakeModel::new([Reply::Text(CODE.into())]);
    home.serve(&model);
    let mut cmd = home.command(&["-m", "local:m", "-p", "go", "--theme", theme]);
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1);
    let stderr = File::create(home.0.join("stderr")).unwrap();
    let (pty, end) = Pty::open();
    let out = Stdio::from(end.try_clone().unwrap());
    let mut child = Reaped(cmd.stdout(out).stderr(stderr).spawn().unwrap());
    drop(end);
    let done = child.exits(Duration::from_secs(30));
    let shown = pty.wait_for(Duration::from_secs(10), |s| s.contains("Done."));
    assert!(done && shown, "{:?}", pty.screen());
    pty.screen()
}

/// With stderr elsewhere the answer on stdout is still drawn in color, so
/// in the palette the `theme` setting names, on a terminal whose side
/// haest does not know: `ansi`'s code block gets no tint (one for the
/// wrong side would be a slab across the answer), and a theme with a
/// background of its own gets its own.
#[test]
fn with_stderr_elsewhere_the_answer_takes_the_theme_on_an_unknown_side() {
    let ansi = drawn_with_stderr_elsewhere("ansi");
    assert!(!ansi.contains("\x1b[48;"), "{ansi:?}");
    let dracula = drawn_with_stderr_elsewhere("dracula");
    assert!(dracula.contains("\x1b[48;"), "{dracula:?}");
    // `echo` in Dracula's cyan (#8be9fd), the 256-color palette's nearest;
    // `ansi` draws it in the terminal's own (`36`).
    assert!(dracula.contains("\x1b[38;5;117;"), "{dracula:?}");
}

/// What the stalled model starts its answer with: a paragraph, no line
/// break after it.
const STILL: &str = "Partway through a paragraph";

/// A run caught in the middle of its answer: `haest -p` against a model
/// that stalls after [`STILL`], its control socket (`command`) in `dir`.
/// The run, and its session's id once the session holds the text.
fn mid_answer(home: &Home, dir: &ControlDir, model: &Stalled) -> (Reaped, String) {
    home.serve_at(&model.url());
    let flag = dir.flag();
    let args = ["-p", "go", "-m", "local:m", "--control-socket", "command"];
    let run = Reaped(
        home.command(&[&args[..], &[flag.as_str()]].concat())
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let sid = dir.sid();
    for _ in 0..100 {
        let ring = ctl(home, dir, &["events", &sid, "--json"]);
        if String::from_utf8_lossy(&ring.stdout).contains(STILL) {
            return (run, sid);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("the session never held the answer's start");
}

/// `haest ctl events <id>` on a session still writing its answer shows
/// what it has so far: the stream ends, and what was held is drawn.
#[test]
fn ctl_events_draws_the_answer_a_session_is_still_writing() {
    let (home, dir) = (Home::new("md-ctl"), ControlDir::new("mdctl"));
    let model = Stalled::new(STILL);
    let (run, sid) = mid_answer(&home, &dir, &model);
    let flag = dir.flag();
    let screen = on_a_terminal(home.command(&["ctl", "events", &sid, flag.as_str()]), STILL);
    drop(run);
    assert!(screen.contains(STILL), "{screen}");
}

/// `haest attach`: a session that ends in the middle of an answer leaves
/// what it wrote on the screen.
#[cfg(feature = "daemon")]
#[test]
fn attach_draws_the_answer_a_session_ended_in_the_middle_of() {
    let (home, dir) = (Home::new("md-attach"), ControlDir::new("mdatt"));
    let model = Stalled::new(STILL);
    let (run, sid) = mid_answer(&home, &dir, &model);
    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let flag = dir.flag();
    let attach = Reaped(
        home.command(&["attach", &sid, flag.as_str()])
            .stdin(tty())
            .stdout(tty())
            .stderr(tty())
            .spawn()
            .unwrap(),
    );
    drop(end);
    let attached = pty.wait_for(Duration::from_secs(30), |s| s.contains("Attached to"));
    drop(run);
    let shown = attached && pty.wait_for(Duration::from_secs(30), |s| s.contains(STILL));
    drop(attach);
    assert!(shown, "{}", pty.screen());
}
