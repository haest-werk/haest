//! Which blocks the human is asked once a turn has ended: those in the
//! answer that ended it, of the kinds the host answers (the `anvil`
//! setting), each id once, none already answered in this conversation.
//!
//! An answer to a block is a `<stamp block="<id>"` tag in a user turn: the
//! conversation's history is searched for them (framed by `AnvilMod` or
//! not, the tag is inside), and the ids answered at this terminal are kept
//! too, since a compaction folds old turns into a summary.

use std::collections::HashSet;

use anvil_md::{Block, Fence, Kind, parse};
use haest::{Message, StopReason, settings::AnvilKinds};

use crate::markdown::anvil_fences;

/// The questions a conversation's answers ask, as one front end asks them.
pub(crate) struct Questions {
    kinds: AnvilKinds,
    /// The last answer whose questions were asked, or that was there when
    /// this began: an answer's questions are asked once.
    asked: Option<Vec<String>>,
    /// The ids answered here.
    answered: HashSet<String>,
}

impl Questions {
    /// `kinds` asked; `history`, the conversation as it starts here: the
    /// answer it ends with (a resumed conversation's) is not asked again.
    pub(crate) fn new(kinds: AnvilKinds, history: &[Message]) -> Self {
        Self {
            kinds,
            asked: last_answer(history),
            answered: HashSet::new(),
        }
    }

    /// No kind is asked here (the `anvil` setting is off).
    pub(crate) fn asks_nothing(&self) -> bool {
        self.kinds.is_empty()
    }

    /// The blocks to ask now: those of `history`'s last answer, the first
    /// time it is seen; none when a turn ended any other way (a failed or
    /// interrupted call, a tool still to answer). An unclosed fence is
    /// never asked (§5).
    pub(crate) fn due(&mut self, history: &[Message]) -> Vec<Block> {
        let Some(answer) = last_answer(history) else {
            return Vec::new();
        };
        if self.asked.as_ref() == Some(&answer) {
            return Vec::new();
        }
        let mut answered = stamped(history);
        answered.extend(self.answered.iter().cloned());
        let mut due = Vec::new();
        for block in answerable(answer.iter().map(String::as_str), self.kinds) {
            if let Some(id) = &block.id
                && answered.insert(id.as_str().to_owned())
            {
                due.push(block);
            }
        }
        self.asked = Some(answer);
        due
    }

    /// The block `id` was answered here.
    pub(crate) fn answered(&mut self, id: &str) {
        self.answered.insert(id.to_owned());
    }
}

/// `text`, an answer, holds a block a human could answer: one of the kinds
/// that ask, in a fence that closed.
#[cfg(feature = "daemon")]
pub(crate) fn asks_anything(text: &str) -> bool {
    !answerable([text], AnvilKinds::ALL).is_empty()
}

/// The blocks of `kinds` in the closed fences of an answer's `texts` that
/// have something to answer, in the order written, nested ones included.
fn answerable<'t>(texts: impl IntoIterator<Item = &'t str>, kinds: AnvilKinds) -> Vec<Block> {
    let asks = |block: &Block| match block.kind {
        Kind::Choice => kinds.choice && !block.options.is_empty(),
        Kind::Gallery => kinds.gallery && !block.options.is_empty(),
        Kind::Input => kinds.input && !block.fields.is_empty(),
        Kind::Scale => kinds.scale && !block.dials.is_empty(),
        _ => false,
    };
    let fences = texts.into_iter().flat_map(anvil_fences);
    let docs = fences
        .filter(|f| f.closed)
        .map(|f| parse(&f.body, Fence::Complete));
    docs.flat_map(|doc| doc.walk().filter(|b| asks(b)).cloned().collect::<Vec<_>>())
        .collect()
}

/// The texts of the answer that ended the last turn: the model's messages
/// after the last user turn, when the last of them ended the turn (or ran
/// out of tokens). None when the turn ended any other way.
fn last_answer(history: &[Message]) -> Option<Vec<String>> {
    let after = history
        .iter()
        .rposition(|m| matches!(m, Message::User(_)))
        .map_or(0, |at| at + 1);
    let tail = &history[after..];
    match tail.last() {
        Some(Message::Assistant(a))
            if matches!(a.stop_reason, StopReason::EndTurn | StopReason::MaxTokens) => {}
        _ => return None,
    }
    let texts = tail.iter().filter_map(|m| match m {
        Message::Assistant(a) => Some(a.text()),
        _ => None,
    });
    Some(texts.collect())
}

/// The block ids a user turn in `history` answered: each `<stamp` tag's
/// `block="..."`, its four escapes read back.
fn stamped(history: &[Message]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for message in history {
        let Message::User(user) = message else {
            continue;
        };
        for rest in user.content.split("<stamp").skip(1) {
            if !rest.starts_with(|c: char| c.is_ascii_whitespace()) {
                continue;
            }
            let tag = rest.split('>').next().unwrap_or_default();
            let at = tag
                .match_indices("block=\"")
                .find(|(i, _)| tag[..*i].ends_with(|c: char| c.is_ascii_whitespace()));
            let Some(value) = at.and_then(|(i, key)| tag[i + key.len()..].split('"').next()) else {
                continue;
            };
            ids.insert(unescape(value));
        }
    }
    ids
}

/// An attribute value as the stamp's one escaping policy wrote it, read
/// back: `&amp;` last, so `&amp;lt;` stays `&lt;`.
fn unescape(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests;
