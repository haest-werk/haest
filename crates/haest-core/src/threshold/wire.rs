//! A [`Meter`] as JSON: one word (`"turn_usd"`), so a `turn_end` event and
//! a `run_end` record say which meter a turn wound down on.

use serde::{Deserialize, Deserializer, Serializer};

use super::{Meter, Scope};

/// Every meter, in the order declared: a new one goes here and in
/// [`Meter::word`], or its word reads as none.
const ALL: [Meter; 8] = [
    Meter::ContextTokens,
    Meter::Steps,
    Meter::Turns,
    Meter::WallTime,
    Meter::Usd(Scope::Turn),
    Meter::Usd(Scope::Conversation),
    Meter::Tokens(Scope::Turn),
    Meter::Tokens(Scope::Conversation),
];

impl Meter {
    /// The word a session file and an event write it as.
    fn word(self) -> &'static str {
        match self {
            Meter::ContextTokens => "context_tokens",
            Meter::Steps => "steps",
            Meter::Turns => "turns",
            Meter::WallTime => "wall_time",
            Meter::Usd(Scope::Turn) => "turn_usd",
            Meter::Usd(Scope::Conversation) => "conversation_usd",
            Meter::Tokens(Scope::Turn) => "turn_tokens",
            Meter::Tokens(Scope::Conversation) => "conversation_tokens",
        }
    }
}

/// An optional meter's word, for a field that skips None.
#[expect(
    clippy::ref_option,
    reason = "serde's `serialize_with` hands the field by reference"
)]
pub(crate) fn meter_word<S: Serializer>(meter: &Option<Meter>, s: S) -> Result<S::Ok, S::Error> {
    match meter {
        Some(meter) => s.serialize_str(meter.word()),
        None => s.serialize_none(),
    }
}

/// An optional meter read back from its word. A word a newer haest added
/// reads as None, so the line is never lost for it (the turn's `stopReason`
/// still says how it ended).
pub(crate) fn meter_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Meter>, D::Error> {
    let word = Option::<String>::deserialize(d)?;
    Ok(word.and_then(|w| ALL.into_iter().find(|m| m.word() == w)))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde::Serialize;

    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Field(
        #[serde(serialize_with = "meter_word", deserialize_with = "meter_or_none")] Option<Meter>,
    );

    /// Every meter reads back as itself from a word of its own; a word this
    /// haest does not know reads as none.
    #[test]
    fn every_meter_is_a_word_of_its_own_and_reads_back() {
        for meter in ALL {
            let line = serde_json::to_string(&Field(Some(meter))).unwrap();
            assert_eq!(
                serde_json::from_str::<Field>(&line).unwrap(),
                Field(Some(meter))
            );
        }
        let words: HashSet<&str> = ALL.iter().map(|m| m.word()).collect();
        assert_eq!(words.len(), ALL.len());
        let newer = serde_json::from_str::<Field>(r#""moon_phase""#).unwrap();
        assert_eq!(newer, Field(None));
    }
}
