//! A [`Limit`] as JSON: the setting that sets it and its number in that
//! setting's unit, `{"setting": "max_turn_steps", "value": 40}`, so a
//! program reading a turn's end (`turn_end`'s `limit`) matches the setting
//! it would change.

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use super::Limit;
use crate::caps::ConversationCap;

#[derive(Serialize, Deserialize)]
struct Wire {
    setting: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<f64>,
}

impl Limit {
    /// Its number in its [`setting`](Self::setting)'s unit: minutes for a
    /// time, USD for a spend, else a count. None for
    /// [`SandboxEdits`](Self::SandboxEdits) and
    /// [`ThinkingSummary`](Self::ThinkingSummary), which have no number.
    ///
    /// ```
    /// use std::time::Duration;
    ///
    /// use haest_core::remedy::Limit;
    ///
    /// assert_eq!(Limit::TurnTime(Duration::from_secs(90)).value(), Some(1.5));
    /// assert_eq!(Limit::SandboxEdits.value(), None);
    /// ```
    #[expect(
        clippy::cast_precision_loss,
        reason = "a token count past 2^53 is no cap anyone sets"
    )]
    pub fn value(&self) -> Option<f64> {
        Some(match *self {
            Limit::TurnSteps(n)
            | Limit::Repeats(n)
            | Limit::AgentTurns(n)
            | Limit::SubagentSteps(n) => f64::from(n),
            Limit::TurnTime(d) | Limit::SubagentTime(d) => d.as_secs_f64() / 60.0,
            Limit::TurnUsd(usd)
            | Limit::SubagentUsd(usd)
            | Limit::Conversation(ConversationCap::Usd(usd)) => usd,
            Limit::TurnTokens(n)
            | Limit::RequestTokens(n)
            | Limit::Conversation(ConversationCap::UnpricedTokens(n)) => n as f64,
            Limit::SandboxEdits | Limit::ThinkingSummary => return None,
        })
    }

    /// The limit `setting` sets, at `value` in its unit; None for a
    /// setting that sets none.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a count read back from its own JSON: whole and not negative"
    )]
    fn of_setting(setting: &str, value: f64) -> Option<Self> {
        let count = value as u64;
        let small = u32::try_from(count).unwrap_or(u32::MAX);
        // Another program's number (RS-INT-13): past any clock is "never".
        let minutes =
            || Duration::try_from_secs_f64((value * 60.0).max(0.0)).unwrap_or(Duration::MAX);
        Some(match setting {
            "max_turn_steps" => Limit::TurnSteps(small),
            "max_turn_minutes" => Limit::TurnTime(minutes()),
            "max_turn_usd" => Limit::TurnUsd(value),
            "max_turn_tokens" => Limit::TurnTokens(count),
            "max_repeats" => Limit::Repeats(small),
            "max_request_tokens" => Limit::RequestTokens(count),
            "max_conversation_usd" => Limit::Conversation(ConversationCap::Usd(value)),
            "max_conversation_tokens" => {
                Limit::Conversation(ConversationCap::UnpricedTokens(count))
            }
            "max_agent_turns" => Limit::AgentTurns(small),
            "workspace" => Limit::SandboxEdits,
            "subagent_steps" => Limit::SubagentSteps(small),
            "subagent_minutes" => Limit::SubagentTime(minutes()),
            "subagent_usd" => Limit::SubagentUsd(value),
            "thinking_display" => Limit::ThinkingSummary,
            _ => return None,
        })
    }
}

impl Serialize for Limit {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let wire = Wire {
            setting: self.setting().to_string(),
            value: self.value(),
        };
        wire.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Limit {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let wire = Wire::deserialize(d)?;
        Limit::of_setting(&wire.setting, wire.value.unwrap_or(0.0))
            .ok_or_else(|| D::Error::custom(format!("no limit is set by \"{}\"", wire.setting)))
    }
}

/// A `turn_end`'s `limit`, read so a setting a newer haest added never loses
/// the event (RS-INT-11): that limit reads as None, and the turn's `error`
/// still says it in words. One that is not a limit's shape is refused.
pub(crate) fn limit_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Limit>, D::Error> {
    let wire = Option::<Wire>::deserialize(d)?;
    Ok(wire.and_then(|w| Limit::of_setting(&w.setting, w.value.unwrap_or(0.0))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every limit reads back as itself; a setting that sets none is refused.
    #[test]
    fn every_limit_is_its_setting_and_value_and_reads_back() {
        let all = [
            Limit::TurnSteps(40),
            Limit::TurnTime(Duration::from_secs(90)),
            Limit::TurnUsd(2.5),
            Limit::TurnTokens(400_000),
            Limit::Repeats(3),
            Limit::RequestTokens(180_000),
            Limit::Conversation(ConversationCap::Usd(10.0)),
            Limit::Conversation(ConversationCap::UnpricedTokens(5_000_000)),
            Limit::AgentTurns(20),
            Limit::SandboxEdits,
            Limit::SubagentSteps(30),
            Limit::SubagentTime(Duration::from_secs(600)),
            Limit::SubagentUsd(0.5),
            Limit::ThinkingSummary,
        ];
        for limit in all {
            let line = serde_json::to_string(&limit).unwrap();
            assert_eq!(
                serde_json::from_str::<Limit>(&line).unwrap(),
                limit,
                "{line}"
            );
        }
        assert_eq!(
            serde_json::to_string(&Limit::TurnSteps(40)).unwrap(),
            r#"{"setting":"max_turn_steps","value":40.0}"#
        );
        assert_eq!(
            serde_json::to_string(&Limit::SandboxEdits).unwrap(),
            r#"{"setting":"workspace"}"#
        );
        let unknown = serde_json::from_str::<Limit>(r#"{"setting":"max_moon","value":1}"#);
        assert!(unknown.is_err());
    }

    /// A time another program wrote past any clock (`1e300` minutes) reads
    /// as "never" instead of panicking every watcher that reads the
    /// `turn_end`; below zero, and a NaN (which JSON cannot carry), as none.
    #[test]
    fn a_time_past_any_clock_reads_as_never() {
        for setting in ["max_turn_minutes", "subagent_minutes"] {
            let line = format!(r#"{{"setting":"{setting}","value":1e300}}"#);
            let read = serde_json::from_str::<Limit>(&line).unwrap();
            let time = |limit| match limit {
                Some(Limit::TurnTime(d) | Limit::SubagentTime(d)) => d,
                other => panic!("{setting}: {other:?}"),
            };
            assert_eq!(time(Some(read)), Duration::MAX);
            for (value, want) in [
                (f64::INFINITY, Duration::MAX),
                (f64::MAX, Duration::MAX),
                (-5.0, Duration::ZERO),
                (f64::NAN, Duration::ZERO),
            ] {
                assert_eq!(time(Limit::of_setting(setting, value)), want, "{value}");
            }
        }
    }
}
