//! Which reports the terminal haest runs on takes, read from its
//! environment.

use super::*;

/// Under tmux a report addresses the pane's record and goes through the
/// passthrough, and no bar goes: tmux 3.8 hands it on to any iTerm2 and any
/// Ghostty, whatever their version. With no pane to address nothing is
/// reported: a passthrough `clear` with no id wipes every record on the
/// terminal outside. A terminal that prints an OSC it does not know gets
/// none.
#[test]
fn the_terminal_is_read_from_its_environment() {
    let pane = tmux_pane();
    assert!(!pane.bar);
    assert_eq!(pane.tmux_pane.as_deref(), Some("tmux.12"));
    let in_tmux = |pane: Option<&str>| {
        let mut vars = vec![
            ("TMUX", "/tmp/t,1,0"),
            ("TERM_PROGRAM", "tmux"),
            ("TERM_PROGRAM_VERSION", "3.8"),
        ];
        vars.extend(pane.map(|p| ("TMUX_PANE", p)));
        target(&vars)
    };
    assert_eq!(in_tmux(None), None, "no pane");
    assert_eq!(in_tmux(Some("")), None, "no pane");
    assert_eq!(in_tmux(Some("12;x")), None, "an id the protocol ignores");
    assert_eq!(target(&[("VTE_VERSION", "5202")]), None);
    for console in ["linux", "linux-16color"] {
        assert_eq!(target(&[("TERM", console)]), None, "{console}");
    }
    let vte = target(&[("VTE_VERSION", "7600")]).unwrap();
    assert!(!vte.bar && vte.tmux_pane.is_none());
}

/// Under GNU screen nothing is reported, whatever runs inside or outside
/// it: screen drops OSC 7501 and 9;4, prints the tail of one longer than
/// its buffer as text, and hands a DCS's text on raw, so tmux's passthrough
/// shows `tmux;` as text. A screen inside tmux has tmux's variables,
/// and a tmux started inside screen has `STY`. A `TERM` of `screen`
/// outside tmux is screen too (over SSH, where `STY` does not go); inside
/// tmux it is tmux's own.
#[test]
fn under_gnu_screen_nothing_is_reported() {
    let in_tmux = |more: &[(&str, &str)]| {
        let mut vars = vec![
            ("TMUX", "/tmp/tmux-501/default,1234,0"),
            ("TMUX_PANE", "%12"),
            ("TERM_PROGRAM", "tmux"),
            ("TERM_PROGRAM_VERSION", "3.8"),
        ];
        vars.extend_from_slice(more);
        target(&vars)
    };
    let sty = ("STY", "4578.ttys025.host");
    assert_eq!(in_tmux(&[sty, ("TERM", "screen")]), None, "screen in tmux");
    let set = in_tmux(&[sty, ("TERM", "xterm-256color")]);
    assert_eq!(set, None, "screen in tmux, its `term` set");
    let tmux_in_screen = in_tmux(&[sty, ("TERM", "tmux-256color")]);
    assert_eq!(tmux_in_screen, None, "tmux in screen");
    let screen = [sty, ("TERM_PROGRAM", "ghostty"), ("TERM", "screen")];
    assert_eq!(target(&screen), None, "screen");
    let over_ssh = target(&[("TERM", "screen.xterm-256color")]);
    assert_eq!(over_ssh, None, "screen over SSH");
    let tmux = in_tmux(&[("TERM", "screen-256color")]).expect("tmux's own TERM");
    assert_eq!(tmux.tmux_pane.as_deref(), Some("tmux.12"));
}

/// The bar goes only to a terminal known to draw it, from the version that
/// does: an older one may show OSC 9 as a notification.
#[test]
fn the_bar_goes_only_where_it_is_drawn() {
    let draws = |vars: &[(&str, &str)]| target(vars).unwrap().bar;
    let program = |name, version| [("TERM_PROGRAM", name), ("TERM_PROGRAM_VERSION", version)];
    assert!(draws(&program("ghostty", "1.2.0")));
    assert!(!draws(&program("ghostty", "1.1.3")));
    assert!(draws(&[("TERM", "xterm-ghostty")]), "over ssh");
    assert!(draws(&program("iTerm.app", "3.6.6")));
    assert!(!draws(&program("iTerm.app", "3.6.5")));
    assert!(draws(&[
        ("TERM_PROGRAM", "iTerm.app"),
        ("TERM_FEATURES", "MBT2ScP")
    ]));
    assert!(!draws(&[
        ("TERM_PROGRAM", "iTerm.app"),
        ("TERM_FEATURES", "MBT2Sc")
    ]));
    assert!(draws(&program("WezTerm", "20250211-084113-a1b2c3d4")));
    assert!(!draws(&program("WezTerm", "20240203-110809-5046fc22")));
    assert!(draws(&program("vscode", "1.97.2")));
    assert!(!draws(&program("vscode", "1.96.4")));
    assert!(draws(&[("WT_SESSION", "7f9a")]));
    assert!(draws(&[("KONSOLE_VERSION", "260400")]));
    assert!(!draws(&[("KONSOLE_VERSION", "250804")]));
    assert!(draws(&[("PTYXIS_VERSION", "48.1")]));
    assert!(!draws(&program("Apple_Terminal", "455")));
    assert!(!draws(&[("TERM", "xterm-256color")]));
    let in_zellij = [("TERM_PROGRAM", "ghostty"), ("ZELLIJ", "0")];
    assert!(
        !draws(&in_zellij),
        "Zellij passes the terminal's variables on"
    );
}
