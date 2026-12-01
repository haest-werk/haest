//! How a resumed durable run answers the calls its stop left with no result.

use crate::{
    agent::Agent,
    messages::ToolCall,
    run::{ReplayedRun, ToolRecord},
    tool::ResumeCall,
    tool_batch::{Redo, tool_batches},
    tool_exec::ToolIndex,
};

impl Agent {
    /// What to do with each call of `run` that has no result. Results land
    /// in call order and the loop flushes before every batch with side
    /// effects, so the first batch of pending calls may have run (each
    /// follows its tool's [`Tool::on_resume_call`](crate::Tool::on_resume_call), given the records it
    /// and its inner calls wrote, or is reported when its tool is gone); a later batch with side effects cannot have started, and a
    /// later read-only one is safe to run again: they run as usual.
    pub(super) fn redo_plan(&self, run: &ReplayedRun) -> (Vec<Redo>, Vec<ToolCall>) {
        let pending = &run.pending;
        let tools = ToolIndex::new(self.deps.tools().callable());
        let first = tool_batches(pending, &tools).first().map_or(0, Vec::len);
        let redo = pending[..first]
            .iter()
            .map(|call| {
                let key = run.key.effect_key(&call.id);
                // Its own, and its inner calls' (`<id>.<n>`), in this run.
                let mine = |r: &ToolRecord| {
                    r.key == key
                        || (inner_of(&r.call_id, &call.id)
                            && r.key == run.key.effect_key(&r.call_id))
                };
                let records: Vec<ToolRecord> =
                    (run.records.iter()).filter(|r| mine(r)).cloned().collect();
                Redo {
                    call: call.clone(),
                    // A tool that is gone now (its MCP server did not
                    // start) was there when the call was cut off: the call
                    // may have run, and is said so.
                    how: tools
                        .get(&call.name)
                        .map_or(Ok(ResumeCall::Report), |t| t.on_resume_call(call, &records)),
                    records: records.into(),
                }
            })
            .collect();
        (redo, pending[first..].to_vec())
    }
}

/// Whether `id` is an inner call of call `of`: `<of>.<n>`, a number after
/// the dot ([`ToolContext::with_durable_run_of`](crate::ToolContext::with_durable_run_of)).
fn inner_of(id: &str, of: &str) -> bool {
    id.strip_prefix(of)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
