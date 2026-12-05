//! The bytes of a report: OSC 7501's `key=value` pairs, its text as base64
//! of one clean line, tmux's passthrough around it, and OSC 9;4's bar.

use std::borrow::Cow;

use base64::{Engine, engine::general_purpose::STANDARD};
use haest::wire::AskKind;

use super::{Asked, Status, Target};
use crate::render::inert::{hides, shortened};

/// The `app` every report repeats: a report replaces its record whole.
const APP: &str = "haest";

/// The most of a `msg` a report carries, in characters: a terminal shows a
/// line of it (the protocol takes up to 2048 bytes).
const MAX_MSG: usize = 200;

/// String Terminator, `ESC \`: what ends an OSC and a DCS.
const ST: &str = "\x1b\\";

/// OSC 7501 reporting `status` (None: the record cleared) to `to`, inside
/// tmux's passthrough when `to` is a tmux pane.
pub(super) fn report(to: &Target, status: Option<&Status>) -> String {
    let mut pairs = vec![format!("state={}", status.map_or("clear", state))];
    if let Some(status) = status {
        if let Status::Blocked(asked) = status {
            pairs.push(format!("kind={}", kind(asked.kind)));
        }
        pairs.push(format!("app={APP}"));
    }
    if let Some(id) = &to.tmux_pane {
        pairs.push(format!("id={id}"));
    }
    if let Some(msg) = status.and_then(msg).and_then(|m| base64_line(&m)) {
        pairs.push(format!("msg={msg}"));
    }
    let osc = format!("\x1b]7501;{}{ST}", pairs.join(":"));
    if to.tmux_pane.is_some() {
        passthrough(&osc)
    } else {
        osc
    }
}

/// OSC 9;4: an indeterminate bar (`on`), or none. Written as cargo writes
/// it, which every terminal that draws one reads.
pub(super) fn bar(on: bool) -> &'static str {
    if on {
        "\x1b]9;4;3;\x1b\\"
    } else {
        "\x1b]9;4;0;\x1b\\"
    }
}

/// The `state` word.
fn state(status: &Status) -> &'static str {
    match status {
        Status::Idle => "idle",
        Status::Working(_) => "working",
        Status::Blocked(_) => "blocked",
        Status::Done => "done",
        Status::Error(_) => "error",
    }
}

/// The `kind` word: OSC 7501's, which the wire's `AskKind` takes its words
/// from; a kind OSC 7501 has no word for reports the one that alarms.
fn kind(kind: AskKind) -> &'static str {
    match kind {
        AskKind::Question => "question",
        _ => "permission",
    }
}

/// What the report's `msg` says, if anything. A question is said in haest's
/// own words, with the tool it holds up: never its text.
fn msg(status: &Status) -> Option<Cow<'_, str>> {
    match status {
        Status::Working(text) | Status::Error(text) => Some(Cow::Borrowed(text)),
        Status::Blocked(Asked {
            kind: AskKind::Question,
            ..
        }) => Some(Cow::Borrowed("Waiting for your answer")),
        Status::Blocked(Asked {
            tool: Some(tool), ..
        }) => Some(Cow::Owned(format!("Allow {tool}?"))),
        Status::Blocked(_) => Some(Cow::Borrowed("Waiting for your approval")),
        Status::Idle | Status::Done => None,
    }
}

/// `text` as one line, then base64; None when nothing is left of it. A
/// terminal drops the whole report when the text holds a control
/// character, a newline or a tab included: each run of them, of whitespace,
/// and of characters that reorder or hide text is one space, and the line
/// is cut at [`MAX_MSG`].
fn base64_line(text: &str) -> Option<String> {
    let parts = |c: char| c.is_control() || c.is_whitespace() || hides(c);
    let words: Vec<&str> = text.split(parts).filter(|w| !w.is_empty()).collect();
    let line = words.join(" ");
    (!line.is_empty()).then(|| STANDARD.encode(shortened(&line, MAX_MSG).as_bytes()))
}

/// `seq` through tmux's passthrough: `ESC P tmux;`, `seq` with each ESC
/// doubled, ST. tmux hands it to the terminal outside as it is; without
/// it, tmux drops an OSC it does not know. It needs `set -g
/// allow-passthrough all`: with `on`, tmux 3.8 hands it on only from a pane
/// in the window on the screen, and drops it while a redraw of the pane is
/// pending (`screen-write.c`), so a haest in another window would leave
/// its `working` behind for good.
fn passthrough(seq: &str) -> String {
    format!("\x1bPtmux;{}{ST}", seq.replace('\x1b', "\x1b\x1b"))
}
