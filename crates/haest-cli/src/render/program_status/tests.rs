use std::collections::HashMap;

use base64::{Engine, engine::general_purpose::STANDARD};
use haest::{LoopEvent, StopReason};

use super::*;
use crate::render::{
    held::tests::asking,
    screen::{Pipe, Tty},
    status::tests::{bash, calling, model_start},
    tests::{tool_result, turn_end},
};

mod turns;

/// The terminal a set of environment variables describes.
fn target(vars: &[(&str, &str)]) -> Option<Target> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Target::of(|name| vars.get(name).cloned())
}

/// A terminal outside tmux that draws the bar.
fn ghostty() -> Target {
    target(&[
        ("TERM_PROGRAM", "ghostty"),
        ("TERM_PROGRAM_VERSION", "1.2.3"),
    ])
    .unwrap()
}

/// tmux 3.8's pane `%12`.
fn tmux_pane() -> Target {
    target(&[
        ("TMUX", "/tmp/tmux-501/default,1234,0"),
        ("TMUX_PANE", "%12"),
        ("TERM_PROGRAM", "tmux"),
        ("TERM_PROGRAM_VERSION", "3.8"),
    ])
    .unwrap()
}

/// A report as the terminal reads it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Read {
    /// Its pairs but `msg`, in order.
    pub(super) pairs: Vec<(String, String)>,
    /// `msg`, decoded.
    pub(super) msg: Option<String>,
}

impl Read {
    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// `state`, and `kind` after a colon when there is one: `blocked:permission`.
    pub(super) fn state(&self) -> String {
        let state = self.get("state").unwrap_or_default();
        match self.get("kind") {
            Some(kind) => format!("{state}:{kind}"),
            None => state.to_owned(),
        }
    }
}

/// The bodies of every OSC in `bytes` (what is between `ESC ]` and ST or
/// BEL), in order, each with whether it came through tmux's passthrough;
/// a passthrough's own content is read the same way, its doubled ESCs
/// single again.
pub(super) fn oscs(bytes: &str) -> Vec<(bool, String)> {
    const DCS: &str = "\x1bPtmux;";
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.find('\x1b') {
        rest = &rest[at..];
        if let Some(inner) = rest.strip_prefix(DCS) {
            // Ends at the first ESC that is not doubled: its `\`.
            let (mut end, chars) = (0, inner.as_bytes());
            while end < chars.len() && !(chars[end] == 0x1b && chars.get(end + 1) == Some(&b'\\')) {
                end += if chars[end] == 0x1b { 2 } else { 1 };
            }
            let content = inner[..end.min(inner.len())].replace("\x1b\x1b", "\x1b");
            found.extend(oscs(&content).into_iter().map(|(_, osc)| (true, osc)));
            rest = &inner[(end + 2).min(inner.len())..];
        } else if let Some(body) = rest.strip_prefix("\x1b]") {
            let end = body
                .find("\x1b\\")
                .or_else(|| body.find('\x07'))
                .unwrap_or(body.len());
            found.push((false, body[..end].to_owned()));
            rest = &body[end..];
        } else {
            rest = &rest[1..];
        }
    }
    found
}

/// The OSC 7501 reports in `bytes`, in order.
pub(super) fn reports(bytes: &str) -> Vec<Read> {
    oscs(bytes)
        .into_iter()
        .filter_map(|(_, osc)| osc.strip_prefix("7501;").map(read))
        .collect()
}

/// The states in `bytes`' reports: `working`, `blocked:permission`.
pub(super) fn states(bytes: &str) -> Vec<String> {
    reports(bytes).iter().map(Read::state).collect()
}

/// The OSC 9;4 states in `bytes`: `3` up, `0` down.
pub(super) fn bars(bytes: &str) -> Vec<String> {
    oscs(bytes)
        .into_iter()
        .filter_map(|(_, osc)| {
            osc.strip_prefix("9;4;")
                .map(|s| s.trim_end_matches(';').to_owned())
        })
        .collect()
}

fn read(body: &str) -> Read {
    let mut pairs = Vec::new();
    let mut msg = None;
    for pair in body.split(':') {
        let (key, value) = pair.split_once('=').expect("a pair is key=value");
        if key == "msg" {
            let bytes = STANDARD.decode(value).expect("msg is standard base64");
            msg = Some(String::from_utf8(bytes).expect("msg is UTF-8"));
        } else {
            pairs.push((key.to_owned(), value.to_owned()));
        }
    }
    Read { pairs, msg }
}

/// Every report repeats `app` (each replaces its record whole); its pairs
/// are only `key=value` joined by `:`, and a `blocked` one says its kind.
#[test]
fn a_report_is_pairs_with_the_app_in_each() {
    let to = ghostty();
    let asked = Asked {
        kind: Kind::Permission,
        msg: "Allow Bash? rm -rf build".into(),
    };
    for status in [
        Status::Idle,
        Status::Working("thinking".into()),
        Status::Blocked(asked),
        Status::Done,
        Status::Error("over budget".into()),
    ] {
        let bytes = encode::report(&to, Some(&status));
        let [(false, osc)] = &oscs(&bytes)[..] else {
            panic!("one raw OSC: {bytes:?}");
        };
        let body = osc.strip_prefix("7501;").unwrap();
        assert!(
            !body.contains(';'),
            "a report with `;` is ignored: {body:?}"
        );
        let read = read(body);
        assert_eq!(read.get("app"), Some("haest"), "{read:?}");
        assert_eq!(read.get("id"), None, "the root record outside tmux");
        assert_eq!(
            read.get("kind").is_some(),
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
    let dirty = "Bash rm -rf \x1b[2J\x1b]0;pwned\x07\r\n\tbuild\u{9b}\u{7f}\u{202e}dlihc\u{200b}";
    let long = "x".repeat(5000);
    for text in [dirty, long.as_str()] {
        let bytes = encode::report(&ghostty(), Some(&Status::Working(text.into())));
        let [read] = &reports(&bytes)[..] else {
            panic!("one report: {bytes:?}");
        };
        let msg = read.msg.as_deref().unwrap();
        let unwanted = |c: char| c.is_control() || crate::render::hides(c);
        assert!(!msg.chars().any(unwanted), "{msg:?}");
        assert!(msg.chars().count() <= 200, "{} chars", msg.chars().count());
        assert!(bytes.len() < 4096, "past the protocol's cap");
    }
    let only_controls = encode::report(&ghostty(), Some(&Status::Working("\x1b\n".into())));
    assert_eq!(reports(&only_controls)[0].msg, None, "nothing left to say");
}

/// Under tmux the report goes through its passthrough, every ESC in it
/// doubled, as the pane's own record; the bar is never wrapped (tmux 3.7+
/// reads it itself).
#[test]
fn under_tmux_the_report_passes_through_as_the_panes_record() {
    let mut status = ProgramStatus::new(Some(tmux_pane()));
    let bytes = status.report(Status::Working("thinking".into())).unwrap();
    let seen = oscs(&bytes);
    let wrapped: Vec<&String> = seen.iter().filter(|(w, _)| *w).map(|(_, o)| o).collect();
    assert_eq!(wrapped.len(), 1, "{bytes:?}");
    assert!(wrapped[0].starts_with("7501;"), "{bytes:?}");
    assert!(
        seen.iter().all(|(w, o)| *w || !o.starts_with("7501;")),
        "a raw report tmux would drop: {bytes:?}"
    );
    assert!(
        seen.iter().any(|(w, o)| !*w && o.starts_with("9;4;3")),
        "the bar, raw: {bytes:?}"
    );
    assert_eq!(reports(&bytes)[0].get("id"), Some("tmux.12"));
    // Inside, every ESC is doubled: a single one would end the passthrough.
    let (passthrough, _bar) = bytes.split_once("\x1b]9;4;").unwrap();
    let inside = passthrough
        .strip_prefix("\x1bPtmux;")
        .and_then(|p| p.strip_suffix("\x1b\\"))
        .unwrap();
    assert!(
        !inside.replace("\x1b\x1b", "").contains('\x1b'),
        "{bytes:?}"
    );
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
    assert!(send(status.working("Bash cargo test")));
    assert!(send(status.report(Status::Done)));
    assert!(!send(status.report(Status::Done)));
    assert_eq!(states(&seen), ["working", "working", "done"]);
    assert_eq!(bars(&seen), ["3", "0"]);
}

/// Print mode's last `done` or `error` is said again on the way out, to
/// stay for the human; any other last status, and every way the human
/// leaves, clears the record. The bar comes down, and nothing is said
/// after.
#[test]
fn the_way_out_keeps_a_result_and_clears_anything_else() {
    let ways = [
        (Status::Done, Exit::Finished, "done"),
        (Status::Error("failed".into()), Exit::Finished, "error"),
        (Status::Working("thinking".into()), Exit::Finished, "clear"),
        (Status::Idle, Exit::Finished, "clear"),
        (Status::Done, Exit::Quit, "clear"),
    ];
    for (last, exit, said) in ways {
        let mut status = ProgramStatus::new(Some(ghostty()));
        let mut seen = status.report(last.clone()).unwrap();
        seen.push_str(&status.exit(exit).unwrap());
        assert_eq!(
            states(&seen).last().map(String::as_str),
            Some(said),
            "{last:?} {exit:?}"
        );
        assert_eq!(bars(&seen).last().map(String::as_str).unwrap_or("0"), "0");
        assert_eq!(status.report(Status::Working("again".into())), None);
        assert_eq!(status.exit(exit), None);
    }
    let mut silent = ProgramStatus::new(Some(ghostty()));
    assert_eq!(silent.exit(Exit::Finished), None, "never told anything");
    let mut off = ProgramStatus::new(None);
    assert_eq!(off.report(Status::Done), None);
}

/// tmux is told the pane's record and wrapped for; the bar goes where it is
/// drawn (tmux 3.7+ draws it, an older tmux does not); a terminal that
/// prints an OSC it does not know gets none.
#[test]
fn the_terminal_is_read_from_its_environment() {
    let pane = tmux_pane();
    assert!(pane.tmux && pane.bar);
    assert_eq!(pane.id.as_deref(), Some("tmux.12"));
    let old_tmux = target(&[
        ("TMUX", "/tmp/t,1,0"),
        ("TMUX_PANE", "%3"),
        ("TERM_PROGRAM", "tmux"),
        ("TERM_PROGRAM_VERSION", "3.6a"),
    ])
    .unwrap();
    assert!(old_tmux.tmux && !old_tmux.bar);
    let odd_pane = target(&[("TMUX", "/tmp/t,1,0"), ("TMUX_PANE", "12;x")]).unwrap();
    assert_eq!(odd_pane.id, None, "an id the protocol would ignore");
    assert_eq!(target(&[("VTE_VERSION", "5202")]), None);
    assert_eq!(target(&[("TERM", "linux")]), None);
    let vte = target(&[("VTE_VERSION", "7600")]).unwrap();
    assert!(!vte.tmux && !vte.bar && vte.id.is_none());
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
    let in_screen = [("TERM_PROGRAM", "ghostty"), ("STY", "1.pts-0.host")];
    assert!(
        !draws(&in_screen),
        "screen passes the terminal's variables on"
    );
}
