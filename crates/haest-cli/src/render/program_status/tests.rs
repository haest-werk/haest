//! What the terminal reads: the bytes of each report and of the way out
//! ([`encoding`]), which terminal takes which ([`terminals`]), and what a
//! whole turn reports through the renderer ([`turns`]). Read back with the
//! binary's tests' own OSC parser.

use std::collections::HashMap;

use super::*;

mod encoding;
#[path = "../../../tests/support/osc.rs"]
mod osc;
mod terminals;
mod turns;

use self::osc::{Report, bars, msgs, oscs, reports, states};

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

/// An approval waiting, for `Bash`.
fn approval() -> Status {
    Status::Blocked(Asked {
        kind: AskKind::Permission,
        tool: Some("Bash".into()),
    })
}
