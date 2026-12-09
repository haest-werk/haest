//! How a durable run ended: [`RunEnd`] (its record), [`RunOutcome`] (what
//! [`Agent::run_durable`](crate::Agent::run_durable) returns), [`RunError`].

use std::io;

use serde::{Deserialize, Serialize};

use super::RunKey;
use crate::{
    EndTurnStatus, TurnOutcome,
    messages::{ErrorKind, StopReason, Usage},
    remedy::Limit,
    threshold::Meter,
};

/// How a durable run ended, as its `run_end` record keeps it: what a second
/// start under the same key returns.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunEnd {
    /// Why the turn ended.
    #[serde(deserialize_with = "crate::words::lenient")]
    pub stop_reason: StopReason,
    /// Which cap stopped it, or what went wrong; absent for a turn that ended normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The text of the turn's last answer.
    #[serde(default)]
    pub text: String,
    /// What the whole run cost, a resumed run's spend before the stop included.
    #[serde(default)]
    pub usage: Usage,
    /// The cap that stopped it ([`TurnOutcome::limit`]). A record an older
    /// haest wrote has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::remedy::limit_or_none"
    )]
    pub limit: Option<Limit>,
    /// What sort of failure ended it ([`TurnOutcome::error_kind`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::words::lenient_opt"
    )]
    pub error_kind: Option<ErrorKind>,
    /// The meter it wound down on ([`TurnOutcome::wound_down`]). A record
    /// an older haest wrote has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::threshold::meter_word",
        deserialize_with = "crate::threshold::meter_from_word"
    )]
    pub wound_down: Option<Meter>,
    /// The status declared by a successful `EndTurn` call.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::words::optional_known_word"
    )]
    pub end_status: Option<EndTurnStatus>,
    /// True when the explicit-end policy exhausted its retries.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended_without_end_turn: bool,
}

impl RunEnd {
    /// A run that ended as `end`, its last answer's text `text`, having
    /// spent `usage`.
    pub(crate) fn new(end: TurnOutcome, text: String, usage: Usage) -> Self {
        Self {
            stop_reason: end.stop_reason,
            error: end.error,
            text,
            usage,
            limit: end.limit,
            error_kind: end.error_kind,
            wound_down: end.wound_down,
            end_status: end.end_status,
            ended_without_end_turn: end.ended_without_end_turn,
        }
    }
}

/// Where a durable run's result came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Served {
    /// The store had nothing under the key: the turn ran, or began stopped
    /// and read nothing ([`RunOutcome::input_unread`]).
    Fresh,
    /// The store had a run that never ended: it went on from where it stopped.
    Resumed,
    /// The store had a run that ended: its result, and nothing ran.
    Stored,
}

/// How a durable run ended: [`RunEnd`] and where it came from.
/// [`Agent::run_durable`](crate::Agent::run_durable) returns it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunOutcome {
    /// Why the turn ended, as [`TurnOutcome::stop_reason`](crate::TurnOutcome::stop_reason)
    /// says: [`StopReason::MaxTokens`] is the model's own output limit, or a
    /// turn cap or the conversation budget, which `limit` names (`error`
    /// alone, for a stored result an older haest wrote).
    pub stop_reason: StopReason,
    /// Which cap stopped it, or what went wrong; None for a turn that ended normally.
    pub error: Option<String>,
    /// The text of the turn's last answer.
    pub text: String,
    /// What the whole run cost, a resumed run's spend before the stop included.
    /// A stored result's usage is what the run cost then: nothing was spent now.
    pub usage: Usage,
    /// The cap that stopped it ([`RunEnd::limit`]); None for a stored
    /// result an older haest wrote.
    pub limit: Option<Limit>,
    /// What sort of failure ended it ([`RunEnd::error_kind`]).
    pub error_kind: Option<ErrorKind>,
    /// The meter it wound down on ([`RunEnd::wound_down`]); None for a
    /// stored result an older haest wrote.
    pub wound_down: Option<Meter>,
    /// The status declared by a successful `EndTurn` call.
    pub end_status: Option<EndTurnStatus>,
    /// True when the explicit-end policy exhausted its retries.
    pub ended_without_end_turn: bool,
    /// Whether the turn ran, went on, or came from the store.
    pub served: Served,
    /// The run never read its input, which is the caller's again
    /// ([`TurnOutcome::input_unread`](crate::TurnOutcome::input_unread)): a
    /// fresh run that began stopped in a busy period the human stopped
    /// first ([`AgentControl::busy`](crate::AgentControl::busy)). It ended
    /// [`StopReason::Aborted`], and nothing was journaled: the store holds
    /// no run under its key.
    pub input_unread: bool,
}

impl RunOutcome {
    pub(crate) fn served(end: RunEnd, served: Served) -> Self {
        Self {
            stop_reason: end.stop_reason,
            error: end.error,
            text: end.text,
            usage: end.usage,
            limit: end.limit,
            error_kind: end.error_kind,
            wound_down: end.wound_down,
            end_status: end.end_status,
            ended_without_end_turn: end.ended_without_end_turn,
            served,
            input_unread: false,
        }
    }

    /// How the run's turn ended, as [`Agent::run`](crate::Agent::run)
    /// would have said it.
    pub fn to_turn_outcome(&self) -> TurnOutcome {
        TurnOutcome {
            error: self.error.clone(),
            limit: self.limit,
            error_kind: self.error_kind,
            wound_down: self.wound_down,
            end_status: self.end_status,
            ended_without_end_turn: self.ended_without_end_turn,
            input_unread: self.input_unread,
            ..TurnOutcome::new(self.stop_reason)
        }
    }
}

/// Why [`Agent::run_durable`](crate::Agent::run_durable) did not run.
/// Nothing was written and no event emitted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    /// The agent has no run store to keep the run in.
    #[error("a durable run needs a run store, and the agent has none")]
    NoStore,
    /// The key names a run that was started with another input.
    #[error("run \"{key}\" was started with another input (input hash {stored}, this one {given})")]
    InputMismatch {
        /// The run's key.
        key: RunKey,
        /// The hash the run's record keeps.
        stored: String,
        /// This input's hash.
        given: String,
    },
    /// The agent's history is not the one the run started on.
    #[error(
        "run \"{key}\" started on a history of {base} messages, and the agent's history does not begin with it ({found} messages)"
    )]
    HistoryMismatch {
        /// The run's key.
        key: RunKey,
        /// How many messages the history held when the run started.
        base: usize,
        /// How many the agent holds now.
        found: usize,
    },
    /// [`Agent::resume_durable`](crate::Agent::resume_durable) found no run
    /// under the key, or one whose input never landed: no turn to go on with.
    #[error("run \"{key}\" has nothing to resume: it never started, or its input never landed")]
    NothingToResume {
        /// The run's key.
        key: RunKey,
    },
    /// A turn of this agent is already running.
    #[error("a turn is already running")]
    TurnRunning,
    /// The store could not load the run.
    #[error("the run store could not load run \"{key}\"")]
    Store {
        /// The run's key.
        key: RunKey,
        /// The store's error.
        #[source]
        source: io::Error,
    },
}

/// Whether a turn that ended so is finished: it ended on its own. An error,
/// an abort or a wait leaves the run resumable (the human's interrupt, an
/// abort, ends it: `run_durable_on` says so on its own).
pub(crate) fn finished(stop: StopReason) -> bool {
    !matches!(
        stop,
        StopReason::Error | StopReason::Aborted | StopReason::Waiting
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{session::SessionRecord, threshold::Scope};

    /// `"usage"` of a run that spent nothing, as a `run_end` line has it.
    const USAGE: &str =
        r#""usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"reasoning":0}"#;

    fn record(end: TurnOutcome) -> SessionRecord {
        let end = RunEnd::new(end, "hi".into(), Usage::default());
        SessionRecord::RunEnd {
            t: 3,
            key: RunKey::new("job"),
            end,
        }
    }

    #[test]
    fn explicit_end_fields_survive_durable_record_round_trip() {
        let legacy = serde_json::to_value(record(TurnOutcome::new(StopReason::EndTurn))).unwrap();
        for (key, value) in [
            ("endStatus", serde_json::json!("blocked")),
            ("endedWithoutEndTurn", serde_json::json!(true)),
        ] {
            assert!(legacy.get(key).is_none());
            let mut written = legacy.clone();
            written[key] = value;
            let read: SessionRecord = serde_json::from_value(written.clone()).unwrap();
            let SessionRecord::RunEnd { end, .. } = read else {
                panic!("expected run_end")
            };
            let served = RunOutcome::served(end, Served::Stored);
            assert_eq!(
                serde_json::to_value(record(served.to_turn_outcome())).unwrap(),
                written
            );
        }
    }

    /// A `run_end` keeps how its turn ended beyond its stop reason: the cap
    /// that stopped it, the failure's sort, the meter it wound down on. Each
    /// is left out when there is none, so a run that had none writes the
    /// line an older haest wrote, byte for byte, and that line reads back as
    /// having none (D3).
    #[test]
    fn a_run_end_keeps_how_its_turn_ended_and_an_older_line_reads_unchanged() {
        let older = format!(
            r#"{{"type":"run_end","t":3,"key":"job","stopReason":"end_turn","text":"hi",{USAGE}}}"#
        );
        let plain = record(TurnOutcome::new(StopReason::EndTurn));
        assert_eq!(serde_json::to_string(&plain).unwrap(), older);
        assert_eq!(
            serde_json::from_str::<SessionRecord>(&older).unwrap(),
            plain
        );

        let mut end =
            TurnOutcome::error(StopReason::MaxTokens, "capped").with_limit(Limit::SubagentSteps(3));
        end.error_kind = Some(ErrorKind::RateLimited);
        end.wound_down = Some(Meter::Usd(Scope::Turn));
        let full = record(end);
        let line = serde_json::to_string(&full).unwrap();
        let fields = r#""limit":{"setting":"subagent_steps","value":3.0},"errorKind":"rate_limited","woundDown":"turn_usd""#;
        assert_eq!(
            line,
            format!(
                r#"{{"type":"run_end","t":3,"key":"job","stopReason":"max_tokens","error":"capped","text":"hi",{USAGE},{fields}}}"#
            )
        );
        assert_eq!(serde_json::from_str::<SessionRecord>(&line).unwrap(), full);
    }
}
