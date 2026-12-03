//! The model's answer in the transcript. Its text streams in pieces; each
//! line goes into the scrollback once it is whole, and the line still being
//! written shows in the pane meanwhile. Every row of answer text is made by
//! [`draw`], the one place to style it (markdown, PLAN D78, plugs in there).

use ratatui::text::Line;

use crate::render::inert;

/// The answer being written: the text of its line not yet whole.
#[derive(Debug, Default)]
pub(super) struct Answer {
    open: String,
}

impl Answer {
    /// A piece of the answer: the lines it makes whole, drawn.
    pub(super) fn push(&mut self, text: &str) -> Vec<Line<'static>> {
        self.open.push_str(text);
        let Some(end) = self.open.rfind('\n') else {
            return Vec::new();
        };
        let whole: String = self.open.drain(..=end).collect();
        draw(&whole[..end])
    }

    /// The line still being written, drawn; None when there is none.
    pub(super) fn open(&self) -> Option<Vec<Line<'static>>> {
        (!self.open.is_empty()).then(|| draw(&self.open))
    }
}

/// Answer text as rows of the transcript, one per line of it: plain text,
/// with nothing in it that could act on the terminal ([`inert`]).
pub(super) fn draw(text: &str) -> Vec<Line<'static>> {
    inert(text)
        .split('\n')
        .map(|line| Line::raw(line.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    /// Pieces become rows only once their line is whole, every character
    /// kept; the line still being written is there to show.
    #[test]
    fn a_line_is_drawn_once_it_is_whole() {
        let mut answer = Answer::default();
        assert!(answer.push("Hel").is_empty());
        assert_eq!(rows(&answer.open().unwrap()), ["Hel"]);
        assert_eq!(rows(&answer.push("lo\nwor")), ["Hello"]);
        assert_eq!(rows(&answer.push("ld\n\nnext\n")), ["world", "", "next"]);
        assert!(answer.open().is_none());
    }

    /// An escape sequence from the model never reaches the terminal raw.
    #[test]
    fn answer_text_is_inert() {
        let drawn = rows(&draw("a\x1b[2Jb"));
        assert!(!drawn[0].contains('\x1b'), "{drawn:?}");
    }
}
