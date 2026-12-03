//! The answer at a terminal and in a file: drawn as markdown only where a
//! human reads it, the model's text byte for byte anywhere else.

mod support;

use std::{
    fs::File,
    process::{Command, Stdio},
    time::Duration,
};

use support::{FakeModel, Home, LOCAL_KEY, Reply, pty::Pty};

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

/// The screen once `cmd` has run on a terminal of its own.
fn on_a_terminal(mut cmd: Command) -> String {
    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut child = cmd.stdout(tty()).stderr(tty()).spawn().unwrap();
    drop(end);
    let done = |s: &str| s.contains("Done.");
    let shown = pty.wait_for(Duration::from_secs(30), done);
    let _ = child.kill();
    let _ = child.wait();
    assert!(shown, "{}", pty.screen());
    pty.screen()
}

/// At a terminal the table is drawn: its delimiter row is gone, its cells
/// are there, and the escape in a cell is shown as its escape.
#[test]
fn at_a_terminal_the_answer_is_drawn() {
    let (_home, _model, cmd) = haest("md-tty", &[]);
    let screen = on_a_terminal(cmd);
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
    let screen = on_a_terminal(cmd);
    assert!(screen.contains("|:-----|------:|"), "{screen}");
}
