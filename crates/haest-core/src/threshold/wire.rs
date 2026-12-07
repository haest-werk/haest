//! A [`Meter`] as JSON: one word (`"turn_usd"`), so a `turn_end` event and
//! a `run_end` record say which meter a turn wound down on.

use serde::{Deserialize, Deserializer, Serializer};

use super::{Meter, Scope};

/// Every meter and its word, the one place either is listed: a new meter
/// goes here, or writing it panics (and a test of every row fails).
const WORDS: [(Meter, &str); 8] = [
    (Meter::ContextTokens, "context_tokens"),
    (Meter::Steps, "steps"),
    (Meter::Turns, "turns"),
    (Meter::WallTime, "wall_time"),
    (Meter::Usd(Scope::Turn), "turn_usd"),
    (Meter::Usd(Scope::Conversation), "conversation_usd"),
    (Meter::Tokens(Scope::Turn), "turn_tokens"),
    (Meter::Tokens(Scope::Conversation), "conversation_tokens"),
];

/// What a word this haest does not know reads as. A newer haest's meter
/// that a turn wound down on still reads as a wind-down, never as an
/// answer (RS-INT-11): a subagent that wound down must not come back as
/// one that finished after a downgrade. The meter it names is then wrong,
/// and only the wind-down is right; the fallback is the one meter every
/// conversation has.
const UNKNOWN_READS_AS: Meter = Meter::ContextTokens;

impl Meter {
    /// The word a session file and an event write it as.
    fn word(self) -> &'static str {
        WORDS
            .iter()
            .find_map(|&(meter, word)| (meter == self).then_some(word))
            .expect("every meter has a row in WORDS")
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
/// reads as [`UNKNOWN_READS_AS`]: the line is never lost for it, and a
/// field that is there still says the turn wound down.
pub(crate) fn meter_from_word<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Meter>, D::Error> {
    let word = Option::<String>::deserialize(d)?;
    Ok(word.map(|w| {
        WORDS
            .iter()
            .find_map(|&(meter, known)| (known == w).then_some(meter))
            .unwrap_or(UNKNOWN_READS_AS)
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde::Serialize;

    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Field(
        #[serde(serialize_with = "meter_word", deserialize_with = "meter_from_word")] Option<Meter>,
    );

    /// Every meter reads back as itself from a word of its own.
    #[test]
    fn every_meter_is_a_word_of_its_own_and_reads_back() {
        for (meter, _) in WORDS {
            let line = serde_json::to_string(&Field(Some(meter))).unwrap();
            assert_eq!(
                serde_json::from_str::<Field>(&line).unwrap(),
                Field(Some(meter))
            );
        }
        let words: HashSet<&str> = WORDS.iter().map(|&(_, w)| w).collect();
        assert_eq!(words.len(), WORDS.len());
        let meters: HashSet<Meter> = WORDS.iter().map(|&(m, _)| m).collect();
        assert_eq!(meters.len(), WORDS.len());
    }

    /// Regression: a word this haest did not know read as none, so after a
    /// downgrade a subagent that wound down read as one that answered. It
    /// still reads as wound down; a field that is absent or null is still none.
    #[test]
    fn a_meter_word_this_haest_does_not_know_still_reads_as_wound_down() {
        let newer = serde_json::from_str::<Field>(r#""moon_phase""#).unwrap();
        assert_eq!(newer, Field(Some(UNKNOWN_READS_AS)));
        assert_eq!(serde_json::from_str::<Field>("null").unwrap(), Field(None));
    }
}
