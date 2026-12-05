//! Where haest tells the terminal nothing: not a byte of OSC 7501 or OSC
//! 9;4, raw or through tmux's passthrough.

use std::{fs::File, time::Duration};

use crate::{
    GHOSTTY,
    running::{Files, haest_on, served},
    support::{Reply, osc::oscs, pty::Pty},
};

/// A case: its name, the arguments it adds, the variables it changes.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);

/// A terminal that takes every report and the bar is told nothing when it
/// is dumb, the Linux console, a VTE that prints an OSC it does not know or
/// GNU screen (in tmux too), with --json, with `term_status = off` by flag
/// or by variable, and when stderr goes into a file.
#[test]
fn nothing_is_reported_where_it_must_not_be() {
    let cases: [Case; 9] = [
        ("dumb", &[], &[("TERM", "dumb")]),
        ("console", &[], &[("TERM", "linux")]),
        ("old-vte", &[], &[("VTE_VERSION", "5202")]),
        (
            "screen",
            &[],
            &[("STY", "4578.ttys025.host"), ("TERM", "screen")],
        ),
        (
            "screen-in-tmux",
            &[],
            &[
                ("STY", "4578.ttys025.host"),
                ("TERM", "screen"),
                ("TMUX", "/tmp/tmux-501/default,4242,0"),
                ("TMUX_PANE", "%12"),
                ("TERM_PROGRAM", "tmux"),
            ],
        ),
        ("json", &["--json"], &[]),
        ("flag-off", &["--term-status", "off"], &[]),
        ("var-off", &[], &[("HAEST_TERM_STATUS", "off")]),
        ("err-file", &[], &[]),
    ];
    for (name, args, vars) in cases {
        let (home, _model) = served(&format!("ts-gate-{name}"), [Reply::Text("hello".into())]);
        let (pty, end) = Pty::open();
        // Later variables win: each case changes the terminal it names.
        let vars = [&GHOSTTY[..], vars].concat();
        let err = home.0.join("err.txt");
        let files = Files {
            err: (name == "err-file").then(|| File::create(&err).unwrap()),
            ..Files::default()
        };
        let args = [args, &["-p", "hi"]].concat();
        let mut haest = haest_on(&home, &args, end, &vars, files);
        let code = haest.code_within(Duration::from_secs(30));
        assert_eq!(code, Some(0), "{name}: {}", pty.screen());
        let whole = pty.wait_for(Duration::from_secs(5), |_| pty.closed());
        assert!(whole, "{name}: the terminal is still open");
        let shown = pty.screen() + &std::fs::read_to_string(&err).unwrap_or_default();
        assert!(
            shown.contains("hello"),
            "{name}: the run answered: {shown:?}"
        );
        let told: Vec<_> = oscs(&shown)
            .into_iter()
            .filter(|o| o.body.starts_with("7501;") || o.body.starts_with("9;4;"))
            .collect();
        assert_eq!(told, [], "{name}: {shown:?}");
    }
}
