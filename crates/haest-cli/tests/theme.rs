//! The `theme` setting and `/theme`, as the `haest` binary draws them: a
//! theme's own colors, 24-bit where the terminal says it takes them, and
//! the nearest of the 256 where it does not; `/theme` switching on the
//! spot, kept with Enter, undone with Ctrl+D; and a theme haest cannot
//! draw in named in one warning.
//!
//! No test sleeps for haest to be ready: `/theme`'s question is answered
//! once the terminal saw it drop what was typed ahead
//! ([`Pty::wait_for_flushes`]), the prompt once the line editor has the
//! terminal ([`Pty::at_prompt`]).

mod support;

use std::{process::Stdio, time::Duration};

use support::{FakeModel, Home, LOCAL_KEY, pty::Pty, reaped::Reaped, stderr};

/// How long a test waits for anything haest shows.
const WAIT: Duration = Duration::from_secs(30);

/// The prompt's mark in a color: `sgr`, its SGR parameters.
fn prompt_in(sgr: &str) -> String {
    format!("\x1b[{sgr}m❯")
}

/// The accent of `ansi` (the terminal's cyan) and of Dracula (its own
/// cyan, 24-bit), as the prompt's mark is drawn in them.
const ANSI_ACCENT: &str = "36";
const DRACULA_ACCENT: &str = "38;2;107;229;253";

/// Dracula's green, 24-bit and as the 256-color palette's nearest.
const DRACULA_GREEN: &str = "38;2;80;250;123";
const DRACULA_GREEN_256: &str = "38;5;84";

/// The interactive `haest` of `home` on a terminal of its own, its
/// variables `vars`.
fn on_a_terminal(home: &Home, vars: &[(&str, &str)]) -> (Pty, Reaped) {
    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut cmd = home.command(&["-m", "local:m", "--ui", "line"]);
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .envs(vars.iter().copied())
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    let child = Reaped(cmd.spawn().unwrap());
    drop(end);
    (pty, child)
}

/// `/theme dracula` draws its sample in Dracula's own colors at once, in
/// 24-bit where `COLORTERM` says the terminal takes it, else in the
/// 256-color palette; Ctrl+D goes back to `ansi`, Enter keeps Dracula for
/// the rest of the run.
#[test]
fn theme_switches_on_the_spot_and_ctrl_d_goes_back() {
    let home = Home::new("theme-pick");
    let model = FakeModel::new([]);
    home.serve(&model);
    let (mut pty, haest) = on_a_terminal(&home, &[("COLORTERM", "truecolor")]);
    assert!(
        pty.at_prompt(0, WAIT, "/theme dracula\n"),
        "{}",
        pty.screen()
    );
    assert!(pty.wait_for_flushes(WAIT, 1), "{}", pty.screen());
    let shown = pty.screen();
    assert!(shown.contains(DRACULA_GREEN), "{shown}");
    assert!(shown.contains(prompt_in(ANSI_ACCENT).as_str()), "{shown}");

    let since = shown.len();
    pty.type_keys("\x04");
    let ansi = |s: &str| s[since..].contains(&prompt_in(ANSI_ACCENT));
    assert!(pty.wait_for(WAIT, ansi), "{:?}", &pty.screen()[since..]);
    assert!(!pty.screen()[since..].contains(&prompt_in(DRACULA_ACCENT)));
    assert!(
        pty.at_prompt(since, WAIT, "/theme dracula\n"),
        "{}",
        pty.screen()
    );

    assert!(pty.wait_for_flushes(WAIT, 2), "{}", pty.screen());
    let since = pty.screen().len();
    pty.type_keys("\n");
    let dracula = |s: &str| s[since..].contains(&prompt_in(DRACULA_ACCENT));
    let kept = pty.wait_for(WAIT, dracula);
    let screen = pty.screen()[since..].to_owned();
    drop(haest);
    assert!(kept, "{screen:?}");
    assert!(screen.contains("theme = \"dracula\""), "{screen:?}");
}

/// Without `COLORTERM`, the same theme is drawn in the 256-color palette:
/// no 24-bit color at all.
#[test]
fn without_24_bit_a_theme_is_drawn_in_256_colors() {
    let home = Home::new("theme-256");
    let model = FakeModel::new([]);
    home.serve(&model);
    let (mut pty, haest) = on_a_terminal(&home, &[("HAEST_THEME", "dracula")]);
    assert!(pty.at_prompt(0, WAIT, "/theme\n"), "{}", pty.screen());
    assert!(pty.wait_for_flushes(WAIT, 1), "{}", pty.screen());
    let since = pty.screen().len();
    pty.type_keys("dracula\n");
    let drawn = pty.wait_for_flushes(WAIT, 2);
    let screen = pty.screen();
    drop(haest);
    assert!(drawn, "{screen}");
    assert!(screen[since..].contains(DRACULA_GREEN_256), "{screen}");
    assert!(
        !screen.contains("38;2;") && !screen.contains("48;2;"),
        "{screen:?}"
    );
}

/// A theme haest has no file or name for, and a file of the human's that
/// is no theme, are each named in one warning, and the run goes on in
/// `ansi`.
#[test]
fn a_theme_that_cannot_be_drawn_is_named_in_one_warning() {
    let home = Home::new("theme-broken");
    let done = || support::Reply::Text("Done.".into());
    let model = FakeModel::new([done(), done()]);
    home.serve(&model);
    let themes = home.0.join(".config/haest/themes");
    std::fs::create_dir_all(&themes).unwrap();
    std::fs::write(themes.join("Broken.tmTheme"), "not a plist").unwrap();
    let key = [LOCAL_KEY];
    for (theme, named) in [
        ("broken", "Broken.tmTheme"),
        ("no-such-theme", "no-such-theme"),
    ] {
        let out = home.haest(&["-m", "local:m", "--theme", theme, "-p", "hi"], &key);
        let err = stderr(&out);
        assert!(out.status.success(), "{err}");
        assert_eq!(err.matches(named).count(), 1, "{err}");
    }
}
