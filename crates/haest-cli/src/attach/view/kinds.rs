//! Which ANVIL kinds the attached session asks its human, from its
//! inventory ([`Inventory::anvil`]). It is asked for as the terminal
//! attaches and answered once no turn runs, so main's answer that streams
//! before the reply is judged when the reply comes: only the last one
//! counts, as only its questions are still open.

use haest::{settings::AnvilKinds, wire::Inventory};
use serde::Deserialize;
use serde_json::Value;

use crate::anvil;

/// The kinds the session asks, or the inventory request still waiting.
#[derive(Debug)]
pub(super) enum Kinds {
    /// Asked with the request `id`; main's last answer, judged once the
    /// reply comes.
    Asked { id: String, last: Option<String> },
    /// The session asks these.
    Known(AnvilKinds),
}

impl Default for Kinds {
    fn default() -> Self {
        Self::Known(AnvilKinds::NONE)
    }
}

impl Kinds {
    /// Main's answer `text` went by: whether to say now that its questions
    /// are not asked here.
    pub(super) fn answer(&mut self, text: String) -> bool {
        match self {
            Self::Known(kinds) => anvil::asks_anything(&text, *kinds),
            Self::Asked { last, .. } => {
                *last = Some(text);
                false
            }
        }
    }

    /// The reply to request `id`, with `result` when it was done: None
    /// when it is not the inventory's; else whether to say now that the
    /// last answer's questions are not asked here. A refused inventory (or
    /// one from a haest older than its `anvil`) names no kind.
    pub(super) fn replied(&mut self, id: &str, result: Option<&Value>) -> Option<bool> {
        let Self::Asked { id: asked, last } = self else {
            return None;
        };
        if asked != id {
            return None;
        }
        let kinds = result.and_then(named).unwrap_or_default();
        let say = last
            .take()
            .is_some_and(|text| anvil::asks_anything(&text, kinds));
        *self = Self::Known(kinds);
        Some(say)
    }
}

/// The kinds an inventory names that this haest knows: a newer one may
/// ask more, which are not drawn as asking here either.
fn named(reply: &Value) -> Option<AnvilKinds> {
    let offered = Inventory::deserialize(reply).ok()?;
    let known = (offered.anvil.iter())
        .map(String::as_str)
        .filter(|w| AnvilKinds::WORDS.contains(w));
    AnvilKinds::from_words(known).ok()
}
