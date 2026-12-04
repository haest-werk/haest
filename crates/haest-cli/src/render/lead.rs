//! The answer set in the transcript's grid (PLAN D85): every row two
//! columns in, where a tool call's name and the human's words start, and a
//! `●` in the margin before an answer's first row, as a tool call's block
//! has one before its header. Only where the answer is drawn as markdown
//! (the line mode at a terminal, the TUI's pane): a file or a pipe gets
//! the model's text as it is.

use crate::markdown::{Line, Span};

/// The columns the answer is set in by.
const MARGIN: usize = 2;

/// What marks an answer's first row, its width [`MARGIN`].
const BULLET: &str = "● ";

/// Whether the answer being drawn has its first row out.
#[derive(Debug, Default)]
pub(crate) struct Lead {
    led: bool,
}

impl Lead {
    /// The columns the answer is drawn in when the screen has `width`.
    pub(crate) fn room(width: usize) -> usize {
        width.saturating_sub(MARGIN).max(1)
    }

    /// `lines`, the answer's next rows, set in: the answer's first row
    /// gets the bullet. A blank row stays blank; a blank row of a code
    /// block has its tint set in all the same.
    pub(crate) fn set(&mut self, lines: Vec<Line>) -> Vec<Line> {
        lead(&mut self.led, lines)
    }

    /// `lines` set in as [`Self::set`] would, not counted as out: rows a
    /// live view shows and draws again.
    pub(crate) fn peek(&self, lines: Vec<Line>) -> Vec<Line> {
        lead(&mut self.led.clone(), lines)
    }

    /// The answer ended: the next one gets a bullet of its own.
    pub(crate) fn end(&mut self) {
        self.led = false;
    }
}

fn lead(led: &mut bool, lines: Vec<Line>) -> Vec<Line> {
    lines
        .into_iter()
        .map(|mut line| {
            if line.spans.is_empty() {
                line.set_in(Vec::new(), MARGIN);
                return line;
            }
            let margin = if *led {
                " ".repeat(MARGIN)
            } else {
                BULLET.into()
            };
            *led = true;
            line.set_in(vec![Span::plain(margin)], MARGIN);
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(texts: &[&str]) -> Vec<Line> {
        let line = |t: &&str| match *t {
            "" => Line::default(),
            t => Line::from(vec![Span::plain(t)]),
        };
        texts.iter().map(line).collect()
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::text).collect()
    }

    /// An answer's first row has the bullet, every other row the margin,
    /// however its rows come; a blank row stays blank, and the next answer
    /// has a bullet of its own.
    #[test]
    fn an_answer_is_led_by_one_bullet_and_set_in() {
        let mut lead = Lead::default();
        assert_eq!(texts(&lead.peek(rows(&["a"]))), ["● a"]);
        assert_eq!(texts(&lead.set(rows(&["a", "", "b"]))), ["● a", "", "  b"]);
        assert_eq!(texts(&lead.set(rows(&["c"]))), ["  c"]);
        lead.end();
        assert_eq!(texts(&lead.set(rows(&["", "d"]))), ["", "● d"]);
    }
}
