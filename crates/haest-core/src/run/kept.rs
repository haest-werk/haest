//! A call's tool records kept in memory as they are written
//! ([`KeptRecords`]): what a resume would hand the call back, at hand
//! before any resume. For haest-code's Code, which asks at a suspend what a
//! resume will ask of the same records. Not part of the API
//! (`__private`).

use std::sync::{Arc, Mutex, MutexGuard};

use super::ToolRecord;
use crate::ToolContext;

/// The tool records written through one context, and through every context
/// given its run ([`ToolContext::with_durable_run_of`]), oldest first: the
/// records a resume would read back from the run's store.
#[derive(Clone, Debug, Default)]
pub struct KeptRecords(Arc<Mutex<Vec<ToolRecord>>>);

impl KeptRecords {
    /// The records written so far.
    pub fn records(&self) -> Vec<ToolRecord> {
        self.lock().clone()
    }

    pub(crate) fn push(&self, record: ToolRecord) {
        self.lock().push(record);
    }

    /// Held only to push or copy, so a poisoned lock is a bug here.
    fn lock(&self) -> MutexGuard<'_, Vec<ToolRecord>> {
        self.0.lock().expect("the kept records' lock poisoned")
    }
}

/// `ctx`, with every tool record written through it from here on kept in
/// memory as well: its own call's ([`ToolContext::recorder`]) and those of
/// the calls given its run ([`ToolContext::with_durable_run_of`]). `ctx`
/// itself is not changed. Outside a durable run nothing is written, and
/// nothing is kept.
pub fn keep_records(ctx: &ToolContext) -> (ToolContext, KeptRecords) {
    let kept = KeptRecords::default();
    let mut ctx = ctx.clone();
    ctx.journal = ctx.journal.map(|journal| journal.keeping(kept.clone()));
    (ctx, kept)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        ShutWorkspace,
        run::{MemoryRunStore, RunKey},
    };

    /// The records of the call and of a call given its run are kept, in
    /// the order written, and land in the store as before; a context not
    /// made from the kept one keeps none.
    #[tokio::test]
    async fn keeps_what_the_call_and_its_inner_calls_record() {
        let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
        let plain = ToolContext::new("/", ShutWorkspace)
            .with_tool_call_id("c1")
            .with_durable_run(key.clone(), store.clone());
        let (ctx, kept) = keep_records(&plain);
        ctx.record(&json!({"at": 1})).await.unwrap();
        let inner = ToolContext::new("/", ShutWorkspace)
            .with_durable_run_of(&ctx)
            .with_tool_call_id("c1.1");
        inner.recorder().note(&json!({"at": 2})).unwrap();
        plain.record(&json!({"at": 3})).await.unwrap();

        let ids: Vec<(String, i64)> = (kept.records().iter())
            .map(|r| (r.call_id.clone(), r.state["at"].as_i64().unwrap()))
            .collect();
        assert_eq!(ids, [("c1".to_string(), 1), ("c1.1".to_string(), 2)]);
        assert_eq!(kept.records()[1].key, key.effect_key("c1.1"));
        assert_eq!(store.lines(&key).len(), 3, "all three landed");
    }

    #[tokio::test]
    async fn keeps_nothing_outside_a_durable_run() {
        let plain = ToolContext::new("/", ShutWorkspace).with_tool_call_id("c1");
        let (ctx, kept) = keep_records(&plain);
        ctx.record(&json!({"at": 1})).await.unwrap();
        assert!(kept.records().is_empty());
    }
}
