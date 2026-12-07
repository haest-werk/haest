//! What a terminal answers the queries haest sends it (OSC 11, DA1, a
//! cursor report), the moment it reads them ([`Pty::answering`]).
//!
//! [`Pty::answering`]: super::Pty::answering

use std::{fs::File, io::Write};

use super::find;

/// What the terminal answers a question it is asked.
#[derive(Clone, Copy)]
pub(crate) enum Answer {
    /// These bytes.
    Text(&'static str),
    /// The bytes this makes of all the terminal showed, the question last:
    /// a cursor report says where the cursor is as it is asked.
    Of(fn(&[u8]) -> String),
}

/// Each question of `answers` in `shown` past byte `from`, answered on
/// `screen` in order (the first to start, the longer of two that start at
/// one byte): how far `shown` is looked through now. A question still
/// coming stays ahead of that.
pub(super) fn answer(
    screen: &mut File,
    shown: &[u8],
    mut from: usize,
    answers: &[(&str, Answer)],
) -> usize {
    loop {
        let rest = shown.get(from..).unwrap_or_default();
        let next = answers
            .iter()
            .filter_map(|(question, answer)| Some((find(rest, question)?, question.len(), answer)))
            .min_by_key(|(start, len, _)| (*start, std::cmp::Reverse(*len)));
        let Some((start, len, answer)) = next else {
            break;
        };
        let end = from + start + len;
        let bytes = match answer {
            Answer::Text(text) => (*text).to_owned(),
            Answer::Of(make) => make(&shown[..end]),
        };
        screen.write_all(bytes.as_bytes()).unwrap();
        from = end;
    }
    let longest = answers.iter().map(|(q, _)| q.len()).max().unwrap_or(1);
    from.max(shown.len().saturating_sub(longest - 1))
}
