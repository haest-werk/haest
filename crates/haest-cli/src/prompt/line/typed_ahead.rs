//! What the human types while no read is open (a turn runs) waits in the
//! terminal, cooked, for the next read. A Ctrl+C there stops the turn, and
//! the terminal throws that input away with the signal unless it is told
//! not to (`NOFLSH`). Kept, it is taken at the signal, and the next read
//! opens on it, unrun (T57): each line typed a paragraph of its own, after
//! what a read that gave way kept, since it was typed after.
//!
//! A question that reads the terminal meanwhile (an approval's, cooked
//! too) holds it ([`Reader::stdin`](crate::term::Reader::stdin)): its
//! Ctrl+C drops what was typed to it, as the terminal did.

use std::{io::IsTerminal, os::fd::RawFd, sync::Arc, time::Duration};

use tokio::{
    signal::unix::{SignalKind, signal},
    task::JoinHandle,
};

use super::{Kept, typed_ahead_into};
use crate::{modes, term::TermUi};

/// Lines typed ahead kept through a Ctrl+C and given back, while this
/// lives.
pub(super) struct TypedAhead {
    /// The terminal keeps its input through the signals its keys make.
    _kept: modes::Changed,
    /// Takes what waits at each Ctrl+C.
    watch: JoinHandle<()>,
}

impl Drop for TypedAhead {
    fn drop(&mut self) {
        self.watch.abort();
    }
}

impl TypedAhead {
    /// Lines typed ahead at `ui`'s terminal go into `kept` at each Ctrl+C
    /// that finds the terminal read by nobody. None where stdin is no
    /// terminal, or SIGINT cannot be watched.
    pub(super) fn keep(ui: Arc<TermUi>, kept: Arc<Kept>) -> Option<Self> {
        if !std::io::stdin().is_terminal() {
            return None;
        }
        // Watched before the terminal keeps its input: a Ctrl+C in
        // between is one the terminal dealt with as ever.
        let mut ctrl_c = signal(SignalKind::interrupt()).ok()?;
        let held = modes::Changed::on(libc::STDIN_FILENO, |m| m.c_lflag |= libc::NOFLSH);
        let watch = tokio::spawn(async move {
            while ctrl_c.recv().await.is_some() {
                let Ok(_nobody_reads) = ui.reader.stdin().try_lock() else {
                    crate::ask::drop_typed_ahead();
                    continue;
                };
                let typed = text(&waiting(libc::STDIN_FILENO));
                if !typed.is_empty() {
                    typed_ahead_into(&kept, &typed);
                }
            }
        });
        Some(Self { _kept: held, watch })
    }
}

/// What waits at the terminal `fd`, typed and not read yet: the lines
/// ended with Enter, and the one still being typed, which a terminal hands
/// over only once it is not canonical. Read without waiting.
fn waiting(fd: RawFd) -> Vec<u8> {
    let _whole = modes::Changed::on(fd, |m| {
        m.c_lflag &= !libc::ICANON;
        m.c_cc[libc::VMIN] = 0;
        m.c_cc[libc::VTIME] = 0;
    });
    let mut bytes = Vec::new();
    while matches!(modes::readable(fd, Duration::ZERO), Ok(true)) {
        match modes::read_byte(fd) {
            Ok(Some(byte)) => bytes.push(byte),
            _ => break,
        }
    }
    bytes
}

/// What `bytes` typed at a cooked terminal say, as the prompt opens on
/// them: each line ended with Enter a paragraph of its own, then the one
/// not ended, blank ones left out; a bracketed paste (`ESC [200~` to
/// `ESC [201~`) as it was, its line ends in it. The escapes other keys
/// send (an arrow's, an Alt key's) and control bytes are left out: none
/// is text.
fn text(bytes: &[u8]) -> String {
    let typed = String::from_utf8_lossy(bytes);
    let mut lines = vec![String::new()];
    let mut pasting = false;
    let mut chars = typed.chars();
    while let Some(c) = chars.next() {
        match c {
            // A control sequence, or an Alt key: ESC and the key.
            '\x1b' if chars.next() == Some('[') => match sequence(&mut chars).as_str() {
                "200~" => pasting = true,
                "201~" => pasting = false,
                _ => {}
            },
            '\x1b' => {}
            '\n' | '\r' if !pasting => lines.push(String::new()),
            '\n' | '\r' => lines.last_mut().unwrap().push('\n'),
            c if c.is_control() && c != '\t' => {}
            c => lines.last_mut().unwrap().push(c),
        }
    }
    lines.retain(|line| !line.trim().is_empty());
    lines.join("\n\n")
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
