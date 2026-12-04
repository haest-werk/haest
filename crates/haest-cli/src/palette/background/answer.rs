//! What the terminal sends back, read a byte at a time as it comes
//! ([`Scan::push`]), each byte looked at once: the answer to OSC 11 (`ESC ]
//! 11 ; <color>`, ended by BEL, `ESC \`, or the next answer's ESC as
//! rxvt-unicode 9.31 ends it), the answer to DA1 (`ESC [ ? <numbers> c`),
//! and the keys around them.

use super::super::rgb::Rgb;

/// What the terminal sent back, as far as it was read.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Answer {
    /// Its background, from its answer to OSC 11.
    pub(super) background: Option<Rgb>,
    /// It answered DA1: no answer comes after it.
    pub(super) answered: bool,
    /// What is in neither answer: keys typed meanwhile, an answer cut off.
    pub(super) keys: Vec<u8>,
}

/// The [`Answer`] so far, and where in a sequence the last byte left it.
#[derive(Debug, Default)]
pub(super) struct Scan {
    answer: Answer,
    at: At,
    /// The bytes of the sequence under way: keys, should it turn out to be
    /// no answer, or be cut off.
    held: Vec<u8>,
    /// How many bytes were pushed.
    pushed: usize,
}

/// Where in a sequence the scan is.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum At {
    /// Between sequences: a byte is a key, or an ESC.
    #[default]
    Ground,
    /// After an ESC.
    Esc,
    /// In an OSC string, after `ESC ]`.
    Osc,
    /// After an ESC in an OSC string: ST's first byte, or (rxvt-unicode)
    /// the string's end and the next sequence's first byte.
    OscEsc,
    /// After `ESC [`.
    Csi,
    /// In DA1's answer, after `ESC [ ?`: its numbers and `;`s.
    Da1,
}

impl Scan {
    /// `byte`, the next one read.
    pub(super) fn push(&mut self, byte: u8) {
        self.pushed += 1;
        self.step(byte);
    }

    /// The terminal answered DA1: nothing comes after it.
    pub(super) fn answered(&self) -> bool {
        self.answer.answered
    }

    /// How many bytes were pushed.
    pub(super) fn pushed(&self) -> usize {
        self.pushed
    }

    /// The answer, a sequence still under way counted as keys.
    pub(super) fn end(mut self) -> Answer {
        self.answer.keys.append(&mut self.held);
        self.answer
    }

    fn step(&mut self, byte: u8) {
        match (self.at, byte) {
            (At::Ground, 0x1b) => self.hold(At::Esc, byte),
            (At::Ground, _) => self.answer.keys.push(byte),
            (At::Esc, b']') => self.hold(At::Osc, byte),
            (At::Esc, b'[') => self.hold(At::Csi, byte),
            (At::Csi, b'?') => self.hold(At::Da1, byte),
            (At::Da1, b'0'..=b'9' | b';') => self.held.push(byte),
            (At::Da1, b'c') => {
                self.held.clear();
                self.answer.answered = true;
                self.at = At::Ground;
            }
            (At::Osc, 0x07) => self.osc_ended(),
            (At::Osc, 0x1b) => self.hold(At::OscEsc, byte),
            (At::Osc, _) => self.held.push(byte),
            (At::OscEsc, b'\\') => {
                self.held.pop();
                self.osc_ended();
            }
            // rxvt-unicode's end: the ESC starts the next sequence.
            (At::OscEsc, _) => {
                self.held.pop();
                self.osc_ended();
                self.hold(At::Esc, 0x1b);
                self.step(byte);
            }
            // No answer after all: what was held is keys, and `byte` starts
            // afresh.
            (At::Esc | At::Csi | At::Da1, _) => {
                self.answer.keys.append(&mut self.held);
                self.at = At::Ground;
                self.step(byte);
            }
        }
    }

    fn hold(&mut self, at: At, byte: u8) {
        self.held.push(byte);
        self.at = at;
    }

    /// The OSC string held (`ESC ]` and its text) ended: the background,
    /// when it answers OSC 11.
    fn osc_ended(&mut self) {
        let text = self.held.get(2..).unwrap_or_default();
        if let Some(color) = text.strip_prefix(b"11;").and_then(color) {
            self.answer.background = Some(color);
        }
        self.held.clear();
        self.at = At::Ground;
    }
}

/// The color in an answer to OSC 11: `rgb:R/G/B` (or rxvt-unicode's
/// `rgba:R/G/B/A`, its alpha not used), each channel 1 to 4 hex digits,
/// scaled to 8 bits as X11 scales them.
fn color(spec: &[u8]) -> Option<Rgb> {
    let spec = std::str::from_utf8(spec).ok()?;
    let (channels, count) = match spec.strip_prefix("rgb:") {
        Some(channels) => (channels, 3),
        None => (spec.strip_prefix("rgba:")?, 4),
    };
    let levels: Vec<u8> = channels.split('/').map(level).collect::<Option<_>>()?;
    match levels[..] {
        [r, g, b, ..] if levels.len() == count => Some((r, g, b)),
        _ => None,
    }
}

/// A channel of 1 to 4 hex digits, scaled to 0 to 255 and rounded.
fn level(hex: &str) -> Option<u8> {
    if !(1..=4).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let max = (1_u32 << (4 * hex.len())) - 1;
    u8::try_from((value * 255 + max / 2) / max).ok()
}

#[cfg(test)]
mod tests;
