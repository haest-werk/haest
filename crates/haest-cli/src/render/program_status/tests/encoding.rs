//! The bytes of a report, of tmux's passthrough around it, of the bar, and
//! of the way out.

use super::*;

/// Every report repeats `app` (each replaces its record whole); its pairs
/// are only `key=value` joined by `:`, and a `blocked` one says its kind.
#[test]
fn a_report_is_pairs_with_the_app_in_each() {
    let to = ghostty();
    for status in [
        Status::Idle,
        Status::Working("thinking".into()),
        approval(),
        Status::Done,
        Status::Error("over budget".into()),
    ] {
        let bytes = encode::report(&to, Some(&status));
        let [osc] = &oscs(&bytes)[..] else {
            panic!("one OSC: {bytes:?}");
        };
        assert!(!osc.wrapped, "{bytes:?}");
        assert_eq!(
            osc.body.matches(';').count(),
            1,
            "a report with `;` in its pairs is ignored: {bytes:?}"
        );
        let report = Report::of(osc).expect("an OSC 7501 report");
        assert_eq!(report.get("app"), Some("haest"), "{report:?}");
        assert_eq!(report.get("id"), None, "the root record outside tmux");
        assert_eq!(
            report.get("kind").is_some(),
            matches!(status, Status::Blocked(_))
        );
    }
    let cleared = reports(&encode::report(&to, None));
    assert_eq!(cleared.len(), 1);
    assert_eq!(cleared[0].state(), "clear");
}

/// A terminal drops a report whose text holds a control character, a
/// newline included: what haest reports is one clean line, cut short.
#[test]
fn a_msg_is_one_line_with_nothing_that_drops_or_hides() {
    let dirty = "Bash \x1b[2J\x1b]0;pwned\x07\r\n\tbuild\u{9b}\u{7f}\u{202e}dlihc\u{200b}";
    let long = "x".repeat(5000);
    for text in [dirty, long.as_str()] {
        let bytes = encode::report(&ghostty(), Some(&Status::Working(text.into())));
        let [msg] = &msgs(&bytes)[..] else {
            panic!("one report that says something: {bytes:?}");
        };
        let unwanted = |c: char| c.is_control() || crate::render::hides(c);
        assert!(!msg.chars().any(unwanted), "{msg:?}");
        assert!(msg.chars().count() <= 200, "{} chars", msg.chars().count());
        assert!(bytes.len() < 4096, "past the protocol's cap");
    }
    let only_controls = encode::report(&ghostty(), Some(&Status::Working("\x1b\n".into())));
    assert_eq!(msgs(&only_controls), Vec::<String>::new(), "nothing to say");
}

/// Under tmux each report goes through its passthrough, every ESC in it
/// doubled, as the pane's own record; no bar goes at all.
#[test]
fn under_tmux_the_report_passes_through_as_the_panes_record() {
    let mut status = ProgramStatus::new(Some(tmux_pane()));
    let mut bytes = status.report(Status::Working("thinking".into())).unwrap();
    bytes.push_str(&status.report(Status::Done).unwrap());
    let seen = oscs(&bytes);
    assert_eq!(seen.len(), 2, "two reports and nothing else: {bytes:?}");
    assert!(
        seen.iter()
            .all(|o| o.wrapped && o.body.starts_with("7501;")),
        "a raw report tmux would drop: {bytes:?}"
    );
    assert_eq!(bars(&bytes), Vec::<String>::new(), "a bar under tmux");
    let panes = reports(&bytes);
    assert!(
        panes.iter().all(|r| r.get("id") == Some("tmux.12")),
        "{panes:?}"
    );
    // Inside, every ESC is doubled: a single one would end the passthrough.
    for inside in bytes.split("\x1bPtmux;").skip(1) {
        let inside = inside.strip_suffix("\x1b\\").unwrap();
        assert!(
            !inside.replace("\x1b\x1b", "").contains('\x1b'),
            "{bytes:?}"
        );
    }
}

/// The same status twice is one report; a new phase is a new one. The bar
/// goes up with the first `working` and down at the turn's end.
#[test]
fn a_status_is_reported_once_and_the_bar_follows_the_turn() {
    let mut status = ProgramStatus::new(Some(ghostty()));
    let mut seen = String::new();
    let mut send = |bytes: Option<String>| bytes.inspect(|b| seen.push_str(b)).is_some();
    assert!(send(status.working("thinking")));
    assert!(!send(status.working("thinking")), "the same phase again");
    assert!(send(status.working("Bash")));
    assert!(send(status.report(Status::Done)));
    assert!(!send(status.report(Status::Done)));
    assert_eq!(states(&seen), ["working", "working", "done"]);
    assert_eq!(bars(&seen), ["3", "0"]);
}

/// On the way out a `done` or `error` print mode reported last is left as
/// it is (the terminal keeps those past an exit): nothing is sent. Any other
/// last status, and every way the human leaves, clears the record and takes
/// the bar down. Nothing is reported after.
#[test]
fn the_way_out_keeps_a_result_and_clears_anything_else() {
    let ways = [
        (Status::Done, Exit::Finished, None),
        (Status::Error("failed".into()), Exit::Finished, None),
        (
            Status::Working("thinking".into()),
            Exit::Finished,
            Some("clear"),
        ),
        (Status::Idle, Exit::Finished, Some("clear")),
        (Status::Done, Exit::Quit, Some("clear")),
    ];
    for (last, exit, said) in ways {
        let mut status = ProgramStatus::new(Some(ghostty()));
        let told = status.report(last.clone()).unwrap();
        let out = status.exit(exit);
        let out_states = out.as_deref().map(states);
        let expected = said.map(|s| vec![s.to_owned()]);
        assert_eq!(out_states, expected, "{last:?} {exit:?}");
        let all = told + out.as_deref().unwrap_or_default();
        assert_eq!(bars(&all).last().map_or("0", String::as_str), "0");
        assert_eq!(status.report(Status::Working("again".into())), None);
        assert_eq!(status.exit(exit), None);
    }
    let mut silent = ProgramStatus::new(Some(ghostty()));
    assert_eq!(silent.exit(Exit::Quit), None, "never told anything");
    let mut off = ProgramStatus::new(None);
    assert_eq!(off.report(Status::Done), None);
}
