//! A light terminal that sets no `COLORFGBG` (macOS Terminal, most of
//! Linux's), as the `haest` binary asks it: OSC 11 on its controlling
//! terminal, then DA1. `ansi`, the default, draws its light tints where the
//! terminal answers that its background is light, and its dark ones where it
//! answers dark, only DA1, or nothing; its answer never shows on the screen.
//!
//! The terminal answers from its own reader the moment it is asked
//! ([`Pty::answering`]): a test's poll would come after haest gave up.

mod support;

use std::{process::Stdio, time::Duration};

use support::{
    FakeModel, Home, LOCAL_KEY, Reply,
    pty::{Pty, in_the_foreground},
    reaped::Reaped,
};

/// How long a test waits for anything haest shows.
const WAIT: Duration = Duration::from_secs(30);

/// What haest asks: OSC 11, then DA1.
const ASKED: &str = "\x1b]11;?\x1b\\\x1b[c";

/// The bar under the human's turn in `ansi`, light and dark, 24-bit.
const LIGHT_BAR: &str = "48;2;235;235;235";
const DARK_BAR: &str = "48;2;55;55;55";

/// The interactive `haest` of `home` on `pty`'s other end, `end`, in the
/// terminal's foreground: `/dev/tty` is that terminal. 24-bit, no
/// `COLORFGBG`.
fn on(home: &Home, end: &std::os::fd::OwnedFd) -> Reaped {
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut cmd = home.command(&["-m", "local:m", "--ui", "line"]);
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .env("COLORTERM", "truecolor")
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    in_the_foreground(&mut cmd);
    Reaped(cmd.spawn().unwrap())
}

/// The human's turn is drawn on `ansi`'s light bar where the terminal
/// answers white, on its dark bar where it answers black or knows no OSC
/// 11 (DA1 alone), and the answer is never on the screen.
#[test]
fn ansi_draws_on_the_side_the_terminal_answers() {
    let answers = [
        ("\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;22c", LIGHT_BAR),
        ("\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;22c", DARK_BAR),
        ("\x1b[?1;2c", DARK_BAR),
    ];
    for (answer, bar) in answers {
        let home = Home::new("light-terminal");
        let model = FakeModel::new([Reply::Text("Done.".into())]);
        home.serve(&model);
        let (mut pty, end) = Pty::answering(ASKED, answer);
        let haest = on(&home, &end);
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
    let home = Home::new("silent-terminal");
    let model = FakeModel::new([Reply::Text("Done.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let haest = on(&home, &end);
    drop(end);
    assert!(pty.at_prompt(0, WAIT, "hi\n"), "{}", pty.screen());
    let done = pty.wait_for(WAIT, |s| s.contains("Done."));
    let screen = pty.screen();
    drop(haest);
    assert!(done, "{screen:?}");
    assert!(screen.contains(ASKED), "{screen:?}");
    assert!(screen.contains(DARK_BAR), "{screen:?}");
}
