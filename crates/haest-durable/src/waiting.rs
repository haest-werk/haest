//! What a waiting run waits for ([`Waiting`]), read from its Wait call's
//! records, and what woke it ([`Woken`]), which a host records through
//! [`DurableSession::wake`](crate::DurableSession::wake).

use haest_core::{
    run::{RecordError, Recorder, ReplayedRun, RunKey, RunStoreRef},
    session::iso_utc,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::time::span;

/// The most an event's payload may be, as JSON: 16 KiB. The model reads it
/// whole, in the Wait call's result, which stays under the
/// [`MAX_TOOL_OUTPUT`](haest_core::tool::MAX_TOOL_OUTPUT) characters any
/// tool's result may put in the context. Send a path or a link to more.
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024;

/// What the Wait tool records of one call: `waiting` when it starts to
/// wait, and what woke it, which the host records on its behalf.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "wait", rename_all = "snake_case")]
pub(crate) enum WaitState {
    /// The call waits: until a time (ms since the Unix epoch), for an
    /// event, or for the first of the two.
    Waiting {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<String>,
        reason: String,
    },
    /// The event came, with what was sent with it.
    Event {
        event: String,
        #[serde(default)]
        payload: Value,
    },
    /// A message came in before the wait was over: it ends early.
    Message,
    /// A record of a kind a newer haest added, never written here. The
    /// call itself records only `waiting`; every other record is what a
    /// host recorded to end the wait, so this one ends it too (RS-INT-11):
    /// the run goes on at its next resume, and the call says the wait ended
    /// but not why (a wake this haest reads, wherever it is among the
    /// records, is said instead). Skipped, a wait for an event alone would wait
    /// for good, as whatever ended it does not end it again. Going on is
    /// the safe side: a Wait call has no side effects, and the calls after
    /// it have not run (they run when it goes on). At worst the model waits
    /// again.
    #[serde(other, skip_serializing)]
    Newer,
}

/// What woke a waiting run, as a host hands it over
/// ([`DurableSession::wake`](crate::DurableSession::wake)).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Woken {
    /// The event the run waits for, with what was sent with it.
    Event {
        /// The event's name.
        event: String,
        /// What came with it (JSON; `null` for nothing).
        payload: Value,
    },
    /// A message came in for the conversation: the wait ends early, and the
    /// message is the next thing the model reads.
    Message,
}

/// What a durable run that waits waits for: the run, its Wait call, and the
/// time and the event it waits for (at least one of the two).
///
/// # Examples
///
/// ```
/// use haest_core::run::{RunKey, replay_run};
/// use haest_durable::Waiting;
///
/// // The Wait call's effect key: what its records are kept under.
/// let key = RunKey::new("s1/1").effect_key("c1");
/// let log = [
///     r#"{"type":"run","t":1,"key":"s1/1","inputHash":"0f","base":0}"#.to_string(),
///     r#"{"type":"message","t":2,"message":{"role":"assistant","content":[{"type":"tool_call","id":"c1","name":"Wait","input":{"seconds":60}}],"provider":"p","model":"m","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"reasoning":0},"stopReason":"tool_use"}}"#.to_string(),
///     format!(r#"{{"type":"tool_state","t":3,"key":"{key}","callId":"c1","state":{{"wait":"waiting","until":60000,"reason":"the build"}}}}"#),
/// ]
/// .join("\n");
/// let run = replay_run(&log).ok_or("no run")?;
/// let waiting = Waiting::of(&run).ok_or("it waits")?;
/// assert_eq!((waiting.until, waiting.reason.as_str()), (Some(60_000), "the build"));
/// assert!(!waiting.due(59_999) && waiting.due(60_000));
/// assert_eq!(waiting.says(0), "until 1970-01-01T00:01:00.000Z (in 1 min): the build");
/// # Ok::<(), &'static str>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Waiting {
    /// The run that waits.
    pub run: RunKey,
    /// Its Wait call.
    pub call_id: String,
    /// Until when, ms since the Unix epoch.
    pub until: Option<u64>,
    /// The event that wakes it.
    pub event: Option<String>,
    /// What the model said it waits for.
    pub reason: String,
    /// Something woke it already (its time came or not): the event, a
    /// message, or a record a newer haest wrote that this one cannot read.
    /// The run goes on when resumed.
    pub woken: bool,
    /// Every call of its last answer that has no result: the Wait call and
    /// any after it, which run when it goes on. They stay open until then.
    pub open_calls: Vec<String>,
}

impl Waiting {
    /// What `run` waits for, or None when it does not: it ended, or none of
    /// its open calls is a Wait that recorded its wait.
    pub fn of(run: &ReplayedRun) -> Option<Self> {
        if run.end.is_some() {
            return None;
        }
        run.pending.iter().find_map(|call| {
            let key = run.key.effect_key(&call.id);
            let states: Vec<WaitState> = (run.records.iter())
                .filter(|r| r.key == key)
                .filter_map(|r| r.read().ok())
                .collect();
            let (until, event, reason) = states.iter().find_map(|s| match s {
                WaitState::Waiting {
                    until,
                    event,
                    reason,
                } => Some((*until, event.clone(), reason.clone())),
                _ => None,
            })?;
            let woken = states
                .iter()
                .any(|s| !matches!(s, WaitState::Waiting { .. }));
            Some(Self {
                run: run.key.clone(),
                call_id: call.id.clone(),
                until,
                event,
                reason,
                woken,
                open_calls: run.pending.iter().map(|c| c.id.clone()).collect(),
            })
        })
    }

    /// Whether it goes on when resumed at `now_ms`: its time came, or
    /// something woke it.
    pub fn due(&self, now_ms: u64) -> bool {
        self.woken || self.until.is_some_and(|until| until <= now_ms)
    }

    /// Whether `event` is the one it waits for.
    pub fn waits_for(&self, event: &str) -> bool {
        self.event.as_deref() == Some(event)
    }

    /// What it waits for, said at `now_ms`, after "waits" or "Waiting":
    /// `until 2026-12-01T09:30:00.000Z (in 18 s), or for the event "deploy":
    /// the build`.
    pub fn says(&self, now_ms: u64) -> String {
        let time = self.until.map(|until| {
            format!(
                "until {} (in {})",
                iso_utc(until),
                span(until.saturating_sub(now_ms))
            )
        });
        let event = (self.event.as_ref()).map(|e| format!("for the event \"{e}\""));
        let what = match (time, event) {
            (Some(time), Some(event)) => format!("{time}, or {event}"),
            (Some(one), None) | (None, Some(one)) => one,
            (None, None) => "for nothing".into(),
        };
        format!("{what}: {}", self.reason)
    }

    /// Record on its Wait call's behalf what woke it, in `store` (the run's):
    /// the call finds it among its records when the run goes on.
    ///
    /// # Errors
    ///
    /// [`RecordError::Encode`] for a payload that is not JSON.
    pub(crate) async fn wake(&self, store: &RunStoreRef, by: Woken) -> Result<(), RecordError> {
        let state = match by {
            Woken::Event { event, payload } => WaitState::Event { event, payload },
            Woken::Message => WaitState::Message,
        };
        Recorder::for_call(store, &self.run, &self.call_id)
            .record(&state)
            .await
    }
}
