//! Which blocks the human is asked once a turn has ended: those in the
//! answer that ended it, of the kinds the host answers (the `anvil`
//! setting), each id once, none already answered in this conversation.
//!
//! An answer to a block is a `<stamp block="<id>"` tag the human sent: one
//! inside the frame `AnvilMod` puts around their turn (a summary or a
//! message that only quotes a stamp answers nothing). The conversation's
//! history is searched for them, and the ids answered at this terminal are
//! kept too, since a compaction folds old turns into a summary. A block
//! answered before is not asked again, and the human is told so
//! ([`Due::answered`]).

use std::collections::HashSet;

use anvil_md::{Block, Fence, Kind, parse};
use haest::{Message, StopReason, mods::__private::anvil::unframed, settings::AnvilKinds};

use super::draw::frames;
use crate::markdown::anvil_fences;

/// The questions a conversation's answers ask, as one front end asks them.
pub(crate) struct Questions {
    kinds: AnvilKinds,
    /// The session the rest is of: a cleared conversation is a new one,
    /// with nothing asked or answered in it.
    session: String,
    /// The last answer whose questions were asked, or that was there when
    /// this began: an answer's questions are asked once.
    asked: Option<LastAnswer>,
    /// The ids answered here.
    answered: HashSet<String>,
}

impl Questions {
    /// `kinds` asked; `history`, the conversation as it starts here in the
    /// session `session`: the answer it ends with (a resumed
    /// conversation's) is not asked again.
    pub(crate) fn new(kinds: AnvilKinds, session: String, history: &[Message]) -> Self {
        Self {
            kinds,
            session,
            asked: LastAnswer::last(history),
            answered: HashSet::new(),
        }
    }

    /// No kind is asked here (the `anvil` setting is off).
    pub(crate) fn asks_nothing(&self) -> bool {
        self.kinds.is_empty()
    }

    /// What to ask now in the session `session`, whose messages are
    /// `history`: the blocks of its last answer, the first time it is seen;
    /// nothing when a turn ended any other way (a failed or interrupted
    /// call, a tool still to answer). An unclosed fence is never asked
    /// (§5). A session other than the last one (`/clear` started it) starts
    /// with nothing asked or answered.
    pub(crate) fn due(&mut self, session: &str, history: &[Message]) -> Due {
        if self.session != session {
            self.session = session.to_owned();
            self.asked = None;
            self.answered.clear();
        }
        let Some(answer) = LastAnswer::last(history) else {
            return Due::default();
        };
        if self.asked.as_ref() == Some(&answer) {
            return Due::default();
        }
        let blocks = answerable(answer.texts.iter().map(String::as_str), self.kinds);
        self.asked = Some(answer);
        if blocks.is_empty() {
            return Due::default();
        }
        let before: HashSet<String> = stamped(history)
            .chain(self.answered.iter().cloned())
            .collect();
        let mut seen = HashSet::new();
        let mut due = Due::default();
        for open in blocks {
            let Some(id) = open.block.id.as_ref().map(|id| id.as_str().to_owned()) else {
                continue;
            };
            // The same id twice in one answer: asked once.
            if !seen.insert(id.clone()) {
                continue;
            }
            if before.contains(&id) {
                due.answered.push(id);
            } else {
                due.blocks.push(open);
            }
        }
        due
    }

    /// The block `id` was answered here.
    pub(crate) fn answered(&mut self, id: &str) {
        self.answered.insert(id.to_owned());
    }
}

/// What an answer asks ([`Questions::due`]).
#[derive(Default)]
pub(crate) struct Due {
    /// The blocks to ask, in the order written.
    pub(crate) blocks: Vec<DueBlock>,
    /// The ids of the blocks it asks that the conversation answered
    /// before: not asked again.
    pub(crate) answered: Vec<String>,
}

/// A block to ask, and how its fence was drawn.
pub(crate) struct DueBlock {
    pub(crate) block: Block,
    /// Its fence was drawn as frames, its rows numbered ([`frames`]); else
    /// as written, and the question lists the rows itself.
    pub(crate) framed: bool,
}

/// `text`, an answer, holds a block a human could answer: one of `kinds`
/// with something to answer, in a fence that closed.
#[cfg(feature = "daemon")]
pub(crate) fn asks_anything(text: &str, kinds: AnvilKinds) -> bool {
    !answerable([text], kinds).is_empty()
}

/// The blocks of `kinds` in the closed fences of an answer's `texts` that
/// have something to answer, in the order written, nested ones included.
fn answerable<'t>(texts: impl IntoIterator<Item = &'t str>, kinds: AnvilKinds) -> Vec<DueBlock> {
    let asks = |block: &Block| match block.kind {
        Kind::Choice => kinds.choice && !block.options.is_empty(),
        Kind::Gallery => kinds.gallery && !block.options.is_empty(),
        Kind::Input => kinds.input && !block.fields.is_empty(),
        Kind::Scale => kinds.scale && !block.dials.is_empty(),
        _ => false,
    };
    let fences = texts
        .into_iter()
        .flat_map(anvil_fences)
        .filter(|f| f.closed);
    fences
        .flat_map(|f| {
            let framed = frames(&f.body);
            let doc = parse(&f.body, Fence::Complete);
            let asked = doc.walk().filter(|b| asks(b));
            let due = asked.map(|b| DueBlock {
                block: b.clone(),
                framed,
            });
            due.collect::<Vec<_>>()
        })
        .collect()
}

/// The answer that ended the last turn, as [`Questions`] tells one from
/// another: where it ends in the history, and its texts. The same text
/// again after a reply is a new answer.
#[derive(PartialEq, Eq)]
struct LastAnswer {
    /// How many messages the history held with it last.
    at: usize,
    texts: Vec<String>,
}

impl LastAnswer {
    /// The model's messages after the last user turn in `history`, when the
    /// last of them ended the turn (or ran out of tokens). None when the
    /// turn ended any other way.
    fn last(history: &[Message]) -> Option<Self> {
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
        Some(Self {
            at: history.len(),
            texts: texts.collect(),
        })
    }
}

/// The block ids the human answered in `history`: each `<stamp` tag's
/// `block="..."` inside the frame of a user turn, its four escapes read
/// back.
fn stamped(history: &[Message]) -> impl Iterator<Item = String> {
    let sent = history.iter().filter_map(|m| match m {
        Message::User(user) => unframed(&user.content),
        _ => None,
    });
    sent.flat_map(|text| text.split("<stamp").skip(1))
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace()))
        .filter_map(|rest| {
            let tag = rest.split('>').next().unwrap_or_default();
            let at = tag
                .match_indices("block=\"")
                .find(|(i, _)| tag[..*i].ends_with(|c: char| c.is_ascii_whitespace()));
            at.and_then(|(i, key)| tag[i + key.len()..].split('"').next())
        })
        .map(unescape)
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
