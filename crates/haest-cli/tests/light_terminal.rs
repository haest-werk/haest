//! A light terminal that sets no `COLORFGBG` (macOS Terminal, most of
//! Linux's), as the `haest` binary queries it: OSC 11 on its controlling
//! terminal, then DA1. `ansi`, the default, draws its light tints where the
//! terminal answers that its background is light, and its dark ones where it
//! answers dark, only DA1, or nothing; its answer never shows on the screen.
//! And where another program may be reading that terminal, or haest does
//! not draw on it, it is not queried at all.
//!
//! The terminal answers from its own reader the moment it is queried
//! ([`Pty::answering`]): a test's poll would come after haest gave up.

mod support;

use std::{
    os::fd::OwnedFd,
    process::{Command, Stdio},
    time::Duration,
};

use support::{
    FakeModel, Home, LOCAL_KEY, Reply,
    pty::{Answer, Pty},
    reaped::Reaped,
    session::in_the_foreground,
};

/// How long a test waits for anything haest shows.
const WAIT: Duration = Duration::from_secs(30);

/// What haest asks: OSC 11, then DA1.
const ASKED: &str = "\x1b]11;?\x1b\\\x1b[c";

/// A white terminal's answers.
const WHITE: &str = "\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;22c";

/// A terminal that answers [`ASKED`] with `answer`.
fn answering(answer: &'static str) -> (Pty, OwnedFd) {
    Pty::answering(&[(ASKED, Answer::Text(answer))])
}

/// The bar under the human's turn in `ansi`, light and dark, 24-bit.
const LIGHT_BAR: &str = "48;2;235;235;235";
const DARK_BAR: &str = "48;2;55;55;55";

/// `cmd` (from a [`Home`]) on the terminal `end`, its stdin, stdout and
/// stderr, in the terminal's foreground: `/dev/tty` is that terminal.
/// 24-bit, no `COLORFGBG`, the model `local:m`.
fn on(mut cmd: Command, end: &OwnedFd) -> Reaped {
    let tty = || Stdio::from(end.try_clone().unwrap());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .env("COLORTERM", "truecolor")
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    in_the_foreground(&mut cmd);
    Reaped(cmd.spawn().unwrap())
}

/// The interactive `haest` of `home` [`on`] `end`.
fn interactive(home: &Home, end: &OwnedFd) -> Reaped {
    on(home.command(&["-m", "local:m", "--ui", "line"]), end)
}

/// A home whose model answers `Done.`.
fn served(name: &str) -> (Home, FakeModel) {
    let home = Home::new(name);
    let model = FakeModel::new([Reply::Text("Done.".into())]);
    home.serve(&model);
    (home, model)
}

/// The human's turn is drawn on `ansi`'s light bar where the terminal
/// answers white, on its dark bar where it answers black or knows no OSC
/// 11 (DA1 alone), and the answer is never on the screen.
#[test]
fn ansi_draws_on_the_side_the_terminal_answers() {
    let answers = [
        (WHITE, LIGHT_BAR),
        ("\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;22c", DARK_BAR),
        ("\x1b[?1;2c", DARK_BAR),
    ];
    for (answer, bar) in answers {
        let (home, _model) = served("light-terminal");
        let (mut pty, end) = answering(answer);
        let haest = interactive(&home, &end);
        drop(end);
        assert!(pty.at_prompt(0, WAIT, "hi\n"), "{}", pty.screen());
        let done = pty.wait_for(WAIT, |s| s.contains("Done."));
        let screen = pty.screen();
        drop(haest);
        assert!(done, "{screen:?}");
        assert_eq!(screen.matches(ASKED).count(), 1, "{screen:?}");
        assert!(screen.contains(bar), "{answer:?}: {screen:?}");
        let other = if bar == LIGHT_BAR {
            DARK_BAR
        } else {
            LIGHT_BAR
        };
        assert!(!screen.contains(other), "{answer:?}: {screen:?}");
        assert!(!screen.contains("rgb:"), "the answer shows: {screen:?}");
    }
}

/// A terminal that answers nothing costs haest a moment, not the run: the
/// prompt opens and the turn is drawn dark.
#[test]
fn a_terminal_that_answers_nothing_is_dark() {
    let (home, _model) = served("silent-terminal");
    let (mut pty, end) = Pty::open();
    let haest = interactive(&home, &end);
    drop(end);
    assert!(pty.at_prompt(0, WAIT, "hi\n"), "{}", pty.screen());
    let done = pty.wait_for(WAIT, |s| s.contains("Done."));
    let screen = pty.screen();
    drop(haest);
    assert!(done, "{screen:?}");
    assert!(screen.contains(ASKED), "{screen:?}");
    assert!(screen.contains(DARK_BAR), "{screen:?}");
}

/// What a white terminal showed while `sh -c script` ran on it in its
/// foreground (`"$0" "$@"` in it is `haest -m local:m <args>`, in a home
/// named `name`), until the answer showed.
fn shown_running(name: &str, script: &str, args: &[&str]) -> String {
    let (home, _model) = served(name);
    let (pty, end) = answering(WHITE);
    let haest = on(
        home.shell(script, &[&["-m", "local:m"], args].concat()),
        &end,
    );
    drop(end);
    let done = pty.wait_for(WAIT, |s| s.contains("Done."));
    let screen = pty.screen();
    drop(haest);
    assert!(done, "{script}: {screen:?}");
    screen
}

/// A program beside haest in a pipeline may read the same terminal (`fzf |
/// haest -p`, `haest -p | less`): querying it would take that program's
/// keys raw and type the answer into it. Through a pipe on stdout, it is
/// not queried.
#[test]
fn through_a_pipe_on_stdout_the_terminal_is_not_queried() {
    let screen = shown_running("pipe-out", r#""$0" "$@" | /bin/cat"#, &["-p", "hi"]);
    assert!(!screen.contains(ASKED), "{screen:?}");
}

/// Nor through a pipe on stdin that what writes it may still write.
#[test]
fn through_a_pipe_on_stdin_still_written_the_terminal_is_not_queried() {
    let script = r#"/bin/sleep 30 | "$0" "$@""#;
    let screen = shown_running("pipe-in", script, &["-p", "hi"]);
    assert!(!screen.contains(ASKED), "{screen:?}");
}

/// A pipe on stdin that haest read to its end (`git diff | haest -p`): what
/// wrote it is done, and the terminal is queried.
#[test]
fn a_pipe_on_stdin_read_to_its_end_lets_the_terminal_be_queried() {
    let screen = shown_running("pipe-read", r#"printf hi | "$0" "$@""#, &["-p"]);
    assert_eq!(screen.matches(ASKED).count(), 1, "{screen:?}");
    assert!(!screen.contains("rgb:"), "the answer shows: {screen:?}");
}

/// `haest -p` typed at a terminal, its prompt to come on stdin, shows its
/// notes (here a theme that names none) before the prompt is typed, not
/// once Ctrl+D ends it: only a pipe on stdin is read before the stream
/// opens.
#[test]
fn print_mode_at_a_terminal_shows_its_notes_before_the_prompt() {
    let (home, _model) = served("print-notes");
    let (mut pty, end) = answering(WHITE);
    let args = ["-m", "local:m", "--theme", "no-such-theme", "-p"];
    let haest = on(home.command(&args), &end);
    drop(end);
    let noted = pty.wait_for(Duration::from_secs(10), |s| s.contains("no-such-theme"));
    assert!(noted, "no note before the prompt: {:?}", pty.screen());
    pty.type_keys("hi\n\x04");
    let done = pty.wait_for(WAIT, |s| s.contains("Done."));
    let screen = pty.screen();
    drop(haest);
    assert!(done, "{screen:?}");
}

/// haest queries only the terminal it draws on: with stderr (where its
/// colors go) or stdout (where the answer is drawn) on another terminal,
/// neither terminal is queried.
#[test]
fn a_terminal_haest_does_not_draw_on_is_not_queried() {
    for elsewhere in ["stderr", "stdout"] {
        let (home, _model) = served("other-terminal");
        let (controlling, end) = answering(WHITE);
        let (other, other_end) = answering(WHITE);
        let on_end = |fd: &OwnedFd| Stdio::from(fd.try_clone().unwrap());
        let (out, err) = match elsewhere {
            "stderr" => (&end, &other_end),
            _ => (&other_end, &end),
        };
        let mut cmd = home.command(&["-m", "local:m", "-p", "hi"]);
        cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
            .env("COLORTERM", "truecolor")
            .stdin(on_end(&end))
            .stdout(on_end(out))
            .stderr(on_end(err));
        in_the_foreground(&mut cmd);
        let mut haest = Reaped(cmd.spawn().unwrap());
        // The command keeps its stdio open too: `other` ends with haest
        // only once it is gone (`controlling` hangs up as haest, its
        // session's leader, exits).
        drop((cmd, end, other_end));
        assert!(haest.exits(WAIT), "{:?}", controlling.screen());
        // Both screens whole: haest's last words may still be unread.
        for pty in [&controlling, &other] {
            let whole = pty.wait_for(WAIT, |_| pty.closed());
            assert!(whole, "{elsewhere}: still open:\n{:?}", pty.screen());
        }
        let screens = [controlling.screen(), other.screen()];
        assert!(screens.iter().any(|s| s.contains("Done.")), "{screens:?}");
        let queried = screens.iter().any(|s| s.contains(ASKED));
        assert!(!queried, "{elsewhere} elsewhere: {screens:?}");
    }
}

/// From a background job, setting the terminal's modes would stop haest
/// (SIGTTOU): the terminal is not queried.
#[test]
fn from_a_background_job_the_terminal_is_not_queried() {
    let script = r#"set -m; "$0" "$@" & wait"#;
    let screen = shown_running("background-job", script, &["-p", "hi"]);
    assert!(!screen.contains(ASKED), "{screen:?}");
}

/// With `--json` nothing is drawn in color: the terminal is not queried.
#[test]
fn with_json_the_terminal_is_not_queried() {
    let args = ["-p", "--json", "hi"];
    let screen = shown_running("json", r#""$0" "$@""#, &args);
    assert!(!screen.contains(ASKED), "{screen:?}");
}
