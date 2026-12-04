//! The answer on stdout: the model's text as it streams, as it is (byte
//! for byte into a file), or drawn as markdown at a terminal
//! (`markdown = auto`): whole lines, each once nothing that follows can
//! change it, and whatever is held once the answer ends, fails or is cut
//! off.

use std::{borrow::Cow, io::Write};

use super::{Renderer, Tone, blocks::Gap, inert, lead::Lead, tone::uncolored};
use crate::markdown::{self, Feed, Line};

/// The answer drawn as markdown.
pub(super) struct Drawing {
    feed: Feed,
    /// The columns to draw in, asked as each line is let out: the
    /// terminal's width may change while the answer streams.
    columns: fn() -> usize,
    /// The terminal opens OSC 8 links.
    links: bool,
    /// The answer set in the transcript's grid.
    lead: Lead,
}

impl Drawing {
    /// The columns the answer's markdown is drawn in, inside its margin.
    fn room(&self) -> usize {
        Lead::room((self.columns)())
    }

    /// How its lines are written: with OSC 8 links or not, and the column
    /// a code block's tint ends at, one short of the screen's edge.
    fn look(&self) -> (bool, usize) {
        (self.links, (self.columns)().saturating_sub(1))
    }
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The answer is drawn as markdown in `columns()` columns; `links`: the
    /// terminal opens OSC 8 links.
    pub(crate) fn markdown(mut self, columns: fn() -> usize, links: bool) -> Self {
        self.drawing = Some(Drawing {
            feed: Feed::default(),
            columns,
            links,
            lead: Lead::default(),
        });
        self
    }

    /// The answer is drawn as markdown: an ANVIL block in it is on the
    /// screen as a frame, its rows numbered. The TUI's pane draws it so
    /// too.
    pub(crate) fn draws_markdown(&self) -> bool {
        self.drawing.is_some()
    }

    /// Answer text, to stdout as it comes.
    pub(super) fn answer(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        // The TUI's pane draws the answer itself (`tui/answer.rs`).
        if self.pane.is_some() {
            return self.put_out(text);
        }
        if let Some(drawing) = &mut self.drawing {
            let lines = drawing.feed.push(text, drawing.room());
            let lines = drawing.lead.set(lines);
            let look = drawing.look();
            return self.drawn(lines, look);
        }
        let text = if self.inert_answer {
            inert(text)
        } else {
            Cow::Borrowed(text)
        };
        if self.prompting() {
            return self.answer_above(&text);
        }
        self.put_out(&text);
        self.open_line = !text.ends_with('\n');
    }

    /// The answer has ended (whole, failed or cut off): what the drawing
    /// holds is drawn, and a line left open is ended. An answer on the
    /// screen is a block: what follows it starts after a blank row.
    pub(super) fn end_answer(&mut self) {
        self.draw_the_rest();
        self.end_line();
        if std::mem::take(&mut self.answered) {
            self.gap = Gap::Block;
        }
    }

    /// What the drawing (or the TUI's pane) holds of the answer, drawn.
    pub(super) fn draw_the_rest(&mut self) {
        if self.pane_answer_end() {
            return;
        }
        if let Some(drawing) = &mut self.drawing {
            let lines = drawing.feed.finish(drawing.room());
            let lines = drawing.lead.set(lines);
            drawing.lead.end();
            let look = drawing.look();
            self.drawn(lines, look);
        }
    }

    /// Drawn lines of the answer, each whole, in the drawing's `look`
    /// ([`Drawing::look`]): on stdout, or above the prompt while it is
    /// open; with no colour under `NO_COLOR`.
    fn drawn(&mut self, lines: Vec<Line>, (links, edge): (bool, usize)) {
        for line in lines {
            let line = if self.no_color { uncolored(line) } else { line };
            let text = markdown::ansi(&line, links) + &markdown::fill(&line, edge);
            if self.prompting() {
                self.put_line(Tone::Plain, text);
            } else {
                self.put_out(&format!("{text}\n"));
            }
        }
    }
}

/// stdout's terminal's width in columns; 80 when it has none.
pub(super) fn columns() -> usize {
    columns_of(libc::STDOUT_FILENO)
}

/// stderr's terminal's width in columns, where tool blocks go; 80 when it
/// has none.
pub(super) fn stderr_columns() -> usize {
    columns_of(libc::STDERR_FILENO)
}

/// The width in columns of the terminal at `fd`; 80 when it is none.
fn columns_of(fd: libc::c_int) -> usize {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[expect(unsafe_code, reason = "ioctl(2) TIOCGWINSZ reads a terminal's size")]
    // SAFETY: TIOCGWINSZ writes one winsize through the pointer, which points
    // at a live one; a descriptor that is not a terminal is an error, and
    // nothing is written then.
    let read = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &raw mut size) };
    match (read, size.ws_col) {
        (0, cols) if cols > 0 => usize::from(cols),
        _ => 80,
    }
}

/// The terminal opens OSC 8 links, as its variables (`var`) say: one known
/// to (iTerm2, WezTerm, kitty, Ghostty, VS Code, Windows Terminal, VTE 0.50
/// and later, Konsole 20.12 and later, foot, Alacritty), or any that
/// `FORCE_HYPERLINK=1` says does (`0` says none does). tmux passes them on
/// only when set up to, so under it they are off.
pub(super) fn opens_links(var: impl Fn(&str) -> Option<String>) -> bool {
    if let Some(force) = var("FORCE_HYPERLINK") {
        return force != "0";
    }
    let at_least = |name: &str, version: u32| {
        var(name)
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v >= version)
    };
    let program = var("TERM_PROGRAM").unwrap_or_default();
    let term = var("TERM").unwrap_or_default();
    if program == "tmux" || term.starts_with("tmux") || term.starts_with("screen") {
        return false;
    }
    matches!(
        program.as_str(),
        "iTerm.app" | "WezTerm" | "vscode" | "ghostty"
    ) || matches!(
        term.as_str(),
        "xterm-kitty" | "xterm-ghostty" | "foot" | "alacritty"
    ) || var("KITTY_WINDOW_ID").is_some()
        || var("WT_SESSION").is_some()
        || at_least("VTE_VERSION", 5000)
        || at_least("KONSOLE_VERSION", 201_200)
}

#[cfg(test)]
mod tests;
