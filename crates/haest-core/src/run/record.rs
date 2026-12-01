//! A tool's own durable state: [`Recorder`] writes it, [`ToolRecord`] is how
//! a resumed run hands it back ([`Tool::on_resume_call`](crate::Tool::on_resume_call)).

use std::fmt;

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::{EffectKey, Journal, RunKey, RunStoreRef};
use crate::deps::now_ms;

/// Why a tool's state could not be written, or read back.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecordError {
    /// The state is not JSON (a map with keys that are not strings, a
    /// `Serialize` that failed).
    #[error("the tool's state is not JSON")]
    Encode(#[source] serde_json::Error),
    /// A record does not read as the state the tool asked for: an older or
    /// a newer format, or another tool's.
    #[error("a saved state of call {call_id} does not read as this tool's")]
    Decode {
        /// The call the record is of.
        call_id: String,
        /// What did not fit.
        #[source]
        source: serde_json::Error,
    },
    /// The record did not land in the run's store (a full disk): what the
    /// tool was about to do would not survive a restart.
    #[error("the tool's state could not be written")]
    Write(#[source] std::io::Error),
}

/// Where one tool call writes its own state while a durable run
/// ([`crate::run`]) runs it: a `tool_state` record beside the run's own,
/// keyed by the call's [`EffectKey`]. [`ToolContext::recorder`](crate::ToolContext::recorder)
/// hands it out; [`ToolContext::record`](crate::ToolContext::record) is the
/// short way.
///
/// Outside a durable run it records nothing ([`is_on`](Self::is_on) is
/// false), so a tool calls it the same way in every run. Recording is
/// write-ahead: when [`record`](Self::record) returns Ok, the record is in
/// the run's store, so a tool records "about to do X" before it does X (and
/// does not do X when it errs). On
/// resume, the tool gets its call's records back, in the order they were
/// written ([`Tool::on_resume_call`](crate::Tool::on_resume_call)).
///
/// Cheap to clone, and `'static`: a tool may hand one to a task it starts.
///
/// # Examples
///
/// ```
/// use haest_core::{ShutWorkspace, ToolContext};
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Sending<'a> {
///     to: &'a str,
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::run::RecordError> {
/// // Outside a durable run: nothing is written, and nothing fails.
/// let ctx = ToolContext::new("/", ShutWorkspace).with_tool_call_id("call-1");
/// assert!(!ctx.recorder().is_on());
/// ctx.record(&Sending { to: "ops" }).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct Recorder {
    to: Option<To>,
}

/// The run's journal and the call the records are of.
#[derive(Clone)]
struct To {
    journal: Journal,
    key: EffectKey,
    call_id: String,
}

/// Which call it records for, if any.
impl fmt::Debug for Recorder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let call = self.to.as_ref().map(|to| &to.call_id);
        f.debug_struct("Recorder").field("call_id", &call).finish()
    }
}

impl Recorder {
    /// The recorder of call `call_id` of the run `journal` writes.
    pub(crate) fn new(journal: Journal, call_id: &str) -> Self {
        let key = journal.key().effect_key(call_id);
        Self {
            to: Some(To {
                journal,
                key,
                call_id: call_id.to_string(),
            }),
        }
    }

    /// The recorder of call `call_id` of the run `run` kept in `store`: for
    /// a host that records on a call's behalf what the call cannot see for
    /// itself (an event that woke it), so the tool finds it among its
    /// records on resume.
    ///
    /// ```
    /// use haest_core::run::{MemoryRunStore, Recorder, RunKey, RunStoreRef};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), haest_core::run::RecordError> {
    /// let store = MemoryRunStore::new();
    /// let run = RunKey::new("job");
    /// let woke = Recorder::for_call(&RunStoreRef::new(store.clone()), &run, "call-1");
    /// woke.record(&serde_json::json!({"woke": "event"})).await?;
    /// assert!(store.lines(&run)[0].contains("\"tool_state\""));
    /// # Ok(())
    /// # }
    /// ```
    pub fn for_call(store: &RunStoreRef, run: &RunKey, call_id: &str) -> Self {
        Self::new(Journal::new(run.clone(), store.sink(run)), call_id)
    }

    /// A recorder that records nothing: what a call outside a durable run
    /// gets.
    pub fn off() -> Self {
        Self::default()
    }

    /// Whether a record lands anywhere: the call runs in a durable run.
    pub fn is_on(&self) -> bool {
        self.to.is_some()
    }

    /// `state` as a record of this call, in the run's store when this
    /// returns. Nothing outside a durable run.
    ///
    /// # Errors
    ///
    /// [`RecordError::Encode`] when `state` is not JSON; nothing is written.
    /// [`RecordError::Write`] when it (or a record before it) did not land.
    pub async fn record<T: Serialize + ?Sized>(&self, state: &T) -> Result<(), RecordError> {
        if self.note(state)?
            && let Some(to) = &self.to
        {
            to.journal.flush().await.map_err(RecordError::Write)?;
        }
        Ok(())
    }

    /// `state` as a record of this call, without waiting for it to land:
    /// it lands before anything recorded after it, and is in the store once
    /// a later [`record`](Self::record) returns. For what is only worth
    /// knowing (a read that finished), where waiting on the store each time
    /// would cost more than losing it to a kill. Nothing outside a durable
    /// run. Returns whether a record was written.
    ///
    /// # Errors
    ///
    /// [`RecordError::Encode`] when `state` is not JSON; nothing is written.
    pub fn note<T: Serialize + ?Sized>(&self, state: &T) -> Result<bool, RecordError> {
        let Some(to) = &self.to else {
            return Ok(false);
        };
        let state = serde_json::to_value(state).map_err(RecordError::Encode)?;
        to.journal.tool_state(&to.key, &to.call_id, state);
        Ok(true)
    }
}

/// One record a tool call wrote ([`Recorder::record`]), as a resumed run
/// hands it back.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ToolRecord {
    /// The call's effect key.
    pub key: EffectKey,
    /// The call's id.
    pub call_id: String,
    /// When it was written, in ms since the epoch.
    pub t: u64,
    /// What the tool recorded, as JSON.
    pub state: Value,
}

impl ToolRecord {
    /// A record of call `call_id` under `key`, written now.
    pub fn new(key: EffectKey, call_id: impl Into<String>, state: Value) -> Self {
        Self {
            key,
            call_id: call_id.into(),
            t: now_ms(),
            state,
        }
    }

    /// The state, as the tool's own type.
    ///
    /// # Errors
    ///
    /// [`RecordError::Decode`] when it does not read as `T`: a record of
    /// an older format, say. A tool's
    /// [`on_resume_call`](crate::Tool::on_resume_call) returns it, and the
    /// call is reported as interrupted, with why.
    ///
    /// # Examples
    ///
    /// ```
    /// use haest_core::run::{RunKey, ToolRecord};
    /// use serde_json::json;
    ///
    /// let key = RunKey::new("job").effect_key("call-1");
    /// let record = ToolRecord::new(key, "call-1", json!({"step": 2}));
    ///
    /// #[derive(serde::Deserialize)]
    /// struct Step {
    ///     step: u32,
    /// }
    /// assert_eq!(record.read::<Step>().map(|s| s.step).ok(), Some(2));
    /// assert!(record.read::<String>().is_err());
    /// ```
    pub fn read<T: DeserializeOwned>(&self) -> Result<T, RecordError> {
        T::deserialize(&self.state).map_err(|source| RecordError::Decode {
            call_id: self.call_id.clone(),
            source,
        })
    }
}

/// Whether `id` is an inner call of call `of`: `<of>.<n>`, a number after
/// the dot ([`ToolContext::with_durable_run_of`](crate::ToolContext::with_durable_run_of)).
///
/// ```
/// use haest_core::run::inner_of;
///
/// assert!(inner_of("call-1.12", "call-1"));
/// assert!(!inner_of("call-1", "call-1") && !inner_of("call-1.x", "call-1"));
/// assert!(!inner_of("call-10.2", "call-1"));
/// ```
pub fn inner_of(id: &str, of: &str) -> bool {
    id.strip_prefix(of)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What call `call_id` of run `run` recorded, and its inner calls
/// ([`inner_of`]), from `records` (any run's, any call's), oldest first:
/// what a resume hands the call
/// ([`Tool::on_resume_call`](crate::Tool::on_resume_call)).
///
/// ```
/// use haest_core::run::{RunKey, ToolRecord, call_records};
/// use serde_json::json;
///
/// let (run, other) = (RunKey::new("job"), RunKey::new("other"));
/// let record = |run: &RunKey, id: &str| ToolRecord::new(run.effect_key(id), id, json!({}));
/// let all = [record(&run, "c1"), record(&run, "c1.2"), record(&run, "c2"), record(&other, "c1")];
/// let mine: Vec<String> = (call_records(&all, &run, "c1").into_iter())
///     .map(|r| r.call_id)
///     .collect();
/// assert_eq!(mine, ["c1", "c1.2"]);
/// ```
pub fn call_records(records: &[ToolRecord], run: &RunKey, call_id: &str) -> Vec<ToolRecord> {
    let mine = |r: &&ToolRecord| {
        (r.call_id == call_id || inner_of(&r.call_id, call_id))
            && r.key == run.effect_key(&r.call_id)
    };
    records.iter().filter(mine).cloned().collect()
}
