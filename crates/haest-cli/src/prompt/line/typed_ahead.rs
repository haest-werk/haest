//! What the human types while no read is open (a turn runs) waits in the
//! terminal, cooked, for the next read. A Ctrl+C there stops the turn, and
//! the terminal throws that input away with the signal unless it is told
//! not to (`NOFLSH`). Kept, it is taken at the signal, and the next read
//! opens on it, unrun (T57): each line typed a paragraph of its own, after
//! what a read that gave way kept, since it was typed after.
//!
//! It is taken by the one watch that hears the signal
//! ([`watch_interrupts`](crate::run::watch_interrupts)), before it stops
//! anything ([`Reader::interrupted`]): the prompt the stop opens again never
//! takes the terminal first, which would leave it read by somebody (the
//! input dropped) or hand the input to the editor as keys (a line typed
//! ahead run).
//!
//! A question that reads the terminal meanwhile (an approval's, cooked
//! too) holds it ([`Reader::stdin`]): its Ctrl+C drops what was typed to
//! it, as the terminal did.
//!
//! At a prompt open with nothing kept, the first line already typed
//! there is taken byte by byte to its Enter ([`queued_line`]) before
//! rustyline reads: its reader drains every available byte in one read
//! and drops what follows the first Enter, and what stays in the
//! terminal past it is what the next read, or a Ctrl+C's take here, is
//! owed (T76).

use std::{io, io::IsTerminal, os::fd::RawFd, sync::Arc, time::Duration};

use haest::wire::GivenBack;

use super::{Kept, typed_ahead_into};
use crate::{
    modes,
    term::{Reader, TermUi},
};

/// Lines typed ahead kept through a Ctrl+C and given back, while this
/// lives.
pub(super) struct TypedAhead {
    /// The terminal keeps its input through the signals its keys make.
    _kept: modes::Changed,
    /// Whose Ctrl+C takes it.
    ui: Arc<TermUi>,
}

impl Drop for TypedAhead {
    fn drop(&mut self) {
        self.ui.reader.keep_typed_ahead(None);
    }
}

impl TypedAhead {
    /// Lines typed ahead at `ui`'s terminal go into `kept` at each Ctrl+C
    /// that finds the terminal read by nobody. None where stdin is no
    /// terminal.
    pub(super) fn keep(ui: Arc<TermUi>, kept: Arc<Kept>) -> Option<Self> {
        if !std::io::stdin().is_terminal() {
            return None;
        }
        let held = modes::Changed::on(libc::STDIN_FILENO, |m| m.c_lflag |= libc::NOFLSH);
        let take = move |reader: &Reader| take(reader, &kept);
        ui.reader.keep_typed_ahead(Some(Box::new(take)));
        Some(Self { _kept: held, ui })
    }
}

/// At a Ctrl+C: what waits at the terminal into `kept` when nobody reads
/// it; dropped when a question does.
fn take(reader: &Reader, kept: &Kept) -> io::Result<()> {
    let Ok(_nobody_reads) = reader.stdin().try_lock() else {
        crate::ask::drop_typed_ahead();
        return Ok(());
    };
    let typed = text(&waiting(libc::STDIN_FILENO)?);
    if !typed.is_empty() {
        typed_ahead_into(kept, &typed);
    }
    Ok(())
}

/// What waits at the terminal `fd`, typed and not read yet: the lines
/// ended with Enter, and the one still being typed, which a terminal hands
/// over only once it is not canonical. Read without waiting.
fn waiting(fd: RawFd) -> io::Result<Vec<u8>> {
    let _whole = modes::Changed::on(fd, |m| {
        m.c_lflag &= !libc::ICANON;
        m.c_cc[libc::VMIN] = 0;
        m.c_cc[libc::VTIME] = 0;
    });
    let mut bytes = Vec::new();
    while modes::readable(fd, Duration::ZERO)? {
        match modes::read_byte(fd) {
            Ok(Some(byte)) => bytes.push(byte),
            Ok(None) => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(bytes)
}

/// What already waits at `fd` to be read: a whole line, once its Enter
/// is taken, or the part typed so far when nothing more is waiting.
/// Taken byte by byte, never past the first Enter outside a paste, so
/// what follows it stays in the terminal. None when nothing waits, or
/// only keys that say nothing waited (arrows, functions).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Queued {
    /// A line, taken whole.
    Line(String),
    /// Typed so far, not ended: the next read opens on it.
    Partial(String),
}

pub(super) fn queued_line(fd: RawFd) -> Option<Queued> {
    if !modes::readable(fd, Duration::ZERO).unwrap_or(false) {
        return None;
    }
    let _whole = modes::Changed::on(fd, |m| {
        m.c_lflag &= !libc::ICANON;
        m.c_cc[libc::VMIN] = 0;
        m.c_cc[libc::VTIME] = 0;
    });
    let mut pushed: Option<u8> = None;
    let mut buf: Vec<u8> = Vec::new();
    let mut pasting = false;
    let mut consumed = false;
    while let Some(b) = next_queued_byte(fd, &mut pushed) {
        consumed = true;
        match b {
            0x1b => {
                if !skip_escape(fd, &mut pushed, &mut pasting) {
                    break;
                }
            }
            b'\r' | b'\n' if !pasting => {
                return Some(Queued::Line(String::from_utf8_lossy(&buf).into_owned()));
            }
            b'\r' | b'\n' => buf.push(b'\n'),
            c if c.is_ascii_control() && c != b'\t' => {}
            c => buf.push(c),
        }
    }
    if !consumed || buf.is_empty() {
        None
    } else {
        Some(Queued::Partial(String::from_utf8_lossy(&buf).into_owned()))
    }
}

/// One CSI key at `fd` (its `ESC [` taken): dropped to its final
/// byte, a paste's own brackets setting `pasting`. False when nothing
/// more waits mid-sequence.
fn csi(fd: RawFd, pushed: &mut Option<u8>, pasting: &mut bool) -> bool {
    let mut seq: Vec<u8> = Vec::new();
    loop {
        let Some(s) = next_queued_byte(fd, pushed) else {
            return false;
        };
        let done = (0x40..=0x7e).contains(&s);
        seq.push(s);
        if done {
            if seq == b"200~" {
                *pasting = true;
            } else if seq == b"201~" {
                *pasting = false;
            }
            return true;
        }
    }
}

/// One escape key at `fd`, dropped as [`text`] drops it, save a
/// paste's own brackets: false when nothing more waits mid-key. A lone
/// Esc takes nothing after it (a control byte is pushed back for the
/// next key); SS3 takes one final byte in `0x40..=0x7e` only, anything
/// else pushed back; an Alt char takes its UTF-8 continuation bytes
/// with it, the byte after the char pushed back.
fn skip_escape(fd: RawFd, pushed: &mut Option<u8>, pasting: &mut bool) -> bool {
    let Some(second) = next_queued_byte(fd, pushed) else {
        return false;
    };
    if second == b'[' {
        csi(fd, pushed, pasting)
    } else if second == b'O' {
        if let Some(s) = next_queued_byte(fd, pushed)
            && !(0x40..=0x7e).contains(&s)
        {
            *pushed = Some(s);
        }
        true
    } else if second.is_ascii_control() {
        *pushed = Some(second);
        true
    } else if second >= 0xC0 {
        loop {
            let Some(s) = next_queued_byte(fd, pushed) else {
                return false;
            };
            if !(0x80..=0xbf).contains(&s) {
                *pushed = Some(s);
                return true;
            }
        }
    } else {
        true
    }
}

/// The next byte waiting at `fd`, without waiting for one: `pushed`
/// back first, when a key's byte turned out to be the next key's.
fn next_queued_byte(fd: RawFd, pushed: &mut Option<u8>) -> Option<u8> {
    if let Some(b) = pushed.take() {
        return Some(b);
    }
    loop {
        if !modes::readable(fd, Duration::ZERO).unwrap_or(false) {
            return None;
        }
        match modes::read_byte(fd) {
            Ok(Some(b)) => return Some(b),
            Ok(None) => return None,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// What `bytes` typed at a cooked terminal say, as the prompt opens on
/// them: each line ended with Enter a paragraph of its own, then the one
/// not ended, blank ones left out; a bracketed paste (`ESC [200~` to
/// `ESC [201~`) as it was, its line ends in it. The escapes other keys
/// send (an arrow's, a function key's, an Alt key's) and control bytes are
/// left out: none is text.
fn text(bytes: &[u8]) -> String {
    let typed = String::from_utf8_lossy(bytes);
    let (mut lines, mut line) = (Vec::new(), String::new());
    let mut pasting = false;
    let mut chars = typed.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // A control sequence: ESC [, its parameters, its final byte.
            '\x1b' if chars.next_if_eq(&'[').is_some() => match sequence(&mut chars).as_str() {
                "200~" => pasting = true,
                "201~" => pasting = false,
                _ => {}
            },
            // ESC O and a final byte: F1-F4, a keypad key, an arrow in
            // application cursor mode. Alt+O then a letter reads the same;
            // that letter is lost.
            '\x1b' if chars.next_if_eq(&'O').is_some() => {
                chars.next_if(|c| ('\x40'..='\x7e').contains(c));
            }
            // An Alt key: ESC and the key, neither of them text. A lone Esc
            // takes nothing after it (a line end, another escape).
            '\x1b' => {
                chars.next_if(|c| !c.is_ascii_control());
            }
            '\n' | '\r' if !pasting => lines.push(std::mem::take(&mut line)),
            '\n' | '\r' => line.push('\n'),
            c if c.is_ascii_control() && c != '\t' => {}
            c => line.push(c),
        }
    }
    lines.push(line);
    lines.retain(|line| !line.trim().is_empty());
    lines.join(GivenBack::BETWEEN)
}

/// The rest of a control sequence after its `ESC [`, taken from `chars`:
/// its parameters, then its final byte (`200~` for a paste's start).
fn sequence(chars: &mut impl Iterator<Item = char>) -> String {
    let mut seq = String::new();
    for c in chars {
        seq.push(c);
        if ('\x40'..='\x7e').contains(&c) {
            break;
        }
    }
    seq
}

#[cfg(test)]
mod tests;
