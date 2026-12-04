//! A terminal for tests: stdout and stderr written to one screen, in the
//! order the renderer writes them, and what a human would see there.

use std::{
    cell::RefCell,
    io::Write,
    rc::Rc,
    time::{Duration, Instant},
};

use haest::LoopEvent;

use super::{Renderer, tests::loop_frame};

/// A [`Tty`] that shows a stream as the CLI does: each event a frame of
/// it, shown ([`Renderer::show_frame`]) at its time after `t0`.
pub(crate) struct Shown {
    pub(crate) tty: Tty,
    pub(crate) r: Renderer<Pipe, Pipe>,
    seq: u64,
    t0: Instant,
}

impl Shown {
    /// `json` mode, stderr a terminal or not (`color`), the spinner `on`.
    pub(crate) fn new(json: bool, color: bool, on: bool) -> Self {
        let tty = Tty::default();
        let (out, err) = tty.pipes();
        let r = Renderer::new(out, err, json, color)
            .inert_answer()
            .with_spinner(on);
        Self {
            tty,
            r,
            seq: 0,
            t0: Instant::now(),
        }
    }

    /// `ms` after `t0`.
    pub(crate) fn at(&self, ms: u64) -> Instant {
        self.t0 + Duration::from_millis(ms)
    }

    /// `ev` comes `ms` after `t0`: true while the spinner spins on.
    pub(crate) fn show(&mut self, ms: u64, ev: LoopEvent) -> bool {
        self.seq += 1;
        let frame = loop_frame(self.seq, ev);
        self.r.show_frame(&frame, self.at(ms))
    }

    /// The spinner's tick `ms` after `t0`.
    pub(crate) fn tick(&mut self, ms: u64) -> bool {
        self.r.tick(self.at(ms))
    }
}

/// Which stream a write went to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stream {
    Out,
    Err,
}

/// Every write, in order: to which stream, and its bytes.
type Writes = Vec<(Stream, Vec<u8>)>;

/// The screen both streams end on.
#[derive(Clone, Default)]
pub(crate) struct Tty {
    writes: Rc<RefCell<Writes>>,
}

/// One stream into a [`Tty`].
pub(crate) struct Pipe {
    to: Stream,
    tty: Tty,
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.tty.writes.borrow_mut().push((self.to, buf.to_vec()));
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Tty {
    /// Its stdout and its stderr.
    pub(crate) fn pipes(&self) -> (Pipe, Pipe) {
        let pipe = |to| Pipe {
            to,
            tty: self.clone(),
        };
        (pipe(Stream::Out), pipe(Stream::Err))
    }

    fn bytes(&self, only: Option<Stream>) -> String {
        let writes = self.writes.borrow();
        let bytes: Vec<u8> = writes
            .iter()
            .filter(|(to, _)| only.is_none_or(|o| o == *to))
            .flat_map(|(_, b)| b.iter().copied())
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    /// What went to stdout, as written.
    pub(crate) fn out(&self) -> String {
        self.bytes(Some(Stream::Out))
    }

    /// What went to stderr, as written.
    pub(crate) fn err(&self) -> String {
        self.bytes(Some(Stream::Err))
    }

    /// The screen's rows, colours left out; the row the cursor waits on,
    /// and any below it, are rows only when something is written on them
    /// (a terminal shows an empty row there as nothing). A carriage return goes
    /// back to the row's start, `ESC [ 2 K` erases the row, `ESC [ n A`
    /// goes `n` rows up, `ESC [ J` erases from the cursor to the screen's
    /// end, a line feed starts the next row (a terminal's `onlcr`).
    pub(crate) fn rows(&self) -> Vec<String> {
        let mut rows: Vec<Vec<char>> = vec![Vec::new()];
        let (mut row, mut col) = (0, 0);
        let bytes = self.bytes(None);
        let mut chars = bytes.chars();
        while let Some(c) = chars.next() {
            match c {
                '\r' => col = 0,
                '\n' => {
                    row += 1;
                    col = 0;
                    if rows.len() == row {
                        rows.push(Vec::new());
                    }
                }
                '\x1b' => {
                    // `ESC [`, its parameters, and the byte that says what it does.
                    let mut csi = String::new();
                    for c in chars.by_ref().skip(1) {
                        csi.push(c);
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                    if csi == "2K" {
                        rows[row].clear();
                    } else if csi == "J" || csi == "0J" {
                        rows[row].truncate(col);
                        rows.truncate(row + 1);
                    } else if let Some(n) = csi.strip_suffix('A') {
                        row = row.saturating_sub(n.parse().unwrap_or(1));
                    }
                }
                c => {
                    let line = &mut rows[row];
                    if col < line.len() {
                        line[col] = c;
                    } else {
                        line.resize(col, ' ');
                        line.push(c);
                    }
                    col += 1;
                }
            }
        }
        while rows.len() > row && rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        rows.iter().map(|r| r.iter().collect()).collect()
    }
}
