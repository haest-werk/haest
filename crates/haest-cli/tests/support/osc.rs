//! What a terminal reads of haest's status reports: every OSC in the bytes
//! it was sent, tmux's passthrough unwrapped, and OSC 7501's pairs. The
//! binary's tests reach it through `support`; the renderer's unit tests
//! include this file by its path.

#![allow(
    dead_code,
    reason = "the binary's tests and the renderer's unit tests use different parts of it"
)]

use base64::{Engine, engine::general_purpose::STANDARD};

/// tmux's passthrough opens with this; ST (`ESC \`) closes it.
const PASSTHROUGH: &str = "\x1bPtmux;";

/// One OSC as the terminal reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Osc {
    /// It came through tmux's passthrough.
    pub(crate) wrapped: bool,
    /// What is between `ESC ]` and ST or BEL.
    pub(crate) body: String,
}

/// Every OSC in `bytes`, in order. A passthrough's content is read the same
/// way, its doubled ESCs single again; it ends at the first ESC that is not
/// doubled.
pub(crate) fn oscs(bytes: &str) -> Vec<Osc> {
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.find('\x1b') {
        rest = &rest[at..];
        if let Some(inner) = rest.strip_prefix(PASSTHROUGH) {
            let raw = inner.as_bytes();
            let mut end = 0;
            while end < raw.len() && !(raw[end] == 0x1b && raw.get(end + 1) == Some(&b'\\')) {
                end += if raw[end] == 0x1b { 2 } else { 1 };
            }
            let end = end.min(raw.len());
            let content = inner[..end].replace("\x1b\x1b", "\x1b");
            let wrapped = oscs(&content).into_iter().map(|osc| Osc {
                wrapped: true,
                ..osc
            });
            found.extend(wrapped);
            rest = &inner[(end + 2).min(inner.len())..];
        } else if let Some(body) = rest.strip_prefix("\x1b]") {
            let end = [body.find("\x1b\\"), body.find('\x07')]
                .into_iter()
                .flatten()
                .min()
                .unwrap_or(body.len());
            let body = body[..end].to_owned();
            found.push(Osc {
                wrapped: false,
                body,
            });
            rest = &rest[2 + end..];
        } else {
            rest = &rest[1..];
        }
    }
    found
}

/// An OSC 7501 report as the terminal reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    /// It came through tmux's passthrough.
    pub(crate) wrapped: bool,
    /// Its `key=value` pairs, in order, `msg` still base64.
    pub(crate) pairs: Vec<(String, String)>,
}

impl Report {
    /// The report in `osc`, if it is one.
    ///
    /// # Panics
    ///
    /// A pair that is not `key=value`: the terminal would ignore the report.
    pub(crate) fn of(osc: &Osc) -> Option<Self> {
        let body = osc.body.strip_prefix("7501;")?;
        let pair = |p: &str| {
            let (k, v) = p.split_once('=').expect("a pair is key=value");
            (k.to_owned(), v.to_owned())
        };
        let pairs = body.split(':').map(pair).collect();
        Some(Self {
            wrapped: osc.wrapped,
            pairs,
        })
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        let pair = self.pairs.iter().find(|(k, _)| k == key);
        pair.map(|(_, v)| v.as_str())
    }

    /// `state`, with `:kind` when it has one: `blocked:permission`.
    pub(crate) fn state(&self) -> String {
        let state = self.get("state").unwrap_or_default();
        match self.get("kind") {
            Some(kind) => format!("{state}:{kind}"),
            None => state.to_owned(),
        }
    }

    /// `msg`, decoded.
    ///
    /// # Panics
    ///
    /// It is not standard base64 of UTF-8.
    pub(crate) fn msg(&self) -> Option<String> {
        let decoded = STANDARD.decode(self.get("msg")?).expect("msg is base64");
        Some(String::from_utf8(decoded).expect("msg is UTF-8"))
    }
}

/// The OSC 7501 reports in `bytes`, in order.
pub(crate) fn reports(bytes: &str) -> Vec<Report> {
    oscs(bytes).iter().filter_map(Report::of).collect()
}

/// The states of `bytes`' reports: `working`, `blocked:permission`.
pub(crate) fn states(bytes: &str) -> Vec<String> {
    reports(bytes).iter().map(Report::state).collect()
}

/// The OSC 9;4 bars in `bytes`, wrapped or not: `3` up, `0` down.
pub(crate) fn bars(bytes: &str) -> Vec<String> {
    let bar = |osc: &Osc| {
        Some(
            osc.body
                .strip_prefix("9;4;")?
                .trim_end_matches(';')
                .to_owned(),
        )
    };
    oscs(bytes).iter().filter_map(bar).collect()
}

/// The `msg` of every report in `bytes` that has one, decoded.
pub(crate) fn msgs(bytes: &str) -> Vec<String> {
    reports(bytes).iter().filter_map(Report::msg).collect()
}
