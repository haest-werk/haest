//! Where a durable turn writes its records: [`Journal`], one run's sink.

use std::{fmt, io};

use serde_json::Value;

use super::{EffectKey, RunEnd, RunKey, ToolRecord, TurnState, kept::KeptRecords};
use crate::{
    deps::now_ms,
    messages::Message,
    session::{SessionRecord, SessionSinkRef},
};

/// One durable run's records, in the order the turn makes them. Cheap to
/// clone: the clones write to the same sink.
#[derive(Clone)]
pub(crate) struct Journal {
    key: RunKey,
    sink: SessionSinkRef,
    /// Where the tool records it writes are kept as well, for a call that
    /// reads its own back before any resume ([`KeptRecords`]).
    kept: Option<KeptRecords>,
}

/// The run it writes.
impl fmt::Debug for Journal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Journal").field(&self.key).finish()
    }
}

impl Journal {
    pub(crate) fn new(key: RunKey, sink: SessionSinkRef) -> Self {
        let kept = None;
        Self { key, sink, kept }
    }

    /// This journal, the tool records it writes from here on kept in
    /// `kept` as well.
    pub(crate) fn keeping(mut self, kept: KeptRecords) -> Self {
        self.kept = Some(kept);
        self
    }

    /// The run's key: every tool call's [`ToolContext::run_key`](crate::ToolContext::run_key).
    pub(crate) fn key(&self) -> &RunKey {
        &self.key
    }

    /// The `run` record: the run starts on `base` messages of history.
    pub(crate) fn started(&self, input_hash: &str, base: usize) {
        self.sink.append(&SessionRecord::Run {
            t: now_ms(),
            key: self.key.clone(),
            input_hash: input_hash.into(),
            base,
        });
    }

    /// A message the turn appended.
    pub(crate) fn message(&self, message: &Message) {
        self.sink.append(&SessionRecord::Message {
            t: now_ms(),
            n: None,
            message: message.clone(),
        });
    }

    /// What the turn caps count now.
    pub(crate) fn turn(&self, state: TurnState) {
        self.sink
            .append(&SessionRecord::Turn { t: now_ms(), state });
    }

    /// A tool call's own state ([`Recorder`](super::Recorder)).
    pub(crate) fn tool_state(&self, key: &EffectKey, call_id: &str, state: Value) {
        if let Some(kept) = &self.kept {
            kept.push(ToolRecord::new(key.clone(), call_id, state.clone()));
        }
        self.sink.append(&SessionRecord::ToolState {
            t: now_ms(),
            key: key.clone(),
            call_id: call_id.into(),
            state,
        });
    }

    /// The `run_end` record: a second start returns `end`.
    pub(crate) fn ended(&self, end: RunEnd) {
        self.sink.append(&SessionRecord::RunEnd {
            t: now_ms(),
            key: self.key.clone(),
            end,
        });
    }

    /// Resolves once every record so far has landed: the intent before the
    /// effect. An error when one did not.
    pub(crate) async fn flush(&self) -> io::Result<()> {
        self.sink.flush().await
    }
}
