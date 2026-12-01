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
    /// wrote, or is reported when its tool is gone); a later batch with side effects cannot have started, and a
    /// later read-only one is safe to run again: they run as usual.
    pub(super) fn redo_plan(&self, run: &ReplayedRun) -> (Vec<Redo>, Vec<ToolCall>) {
        let pending = &run.pending;
        let tools = ToolIndex::new(self.deps.tools().callable());
        let first = tool_batches(pending, &tools).first().map_or(0, Vec::len);
        let redo = pending[..first]
            .iter()
            .map(|call| {
                let key = run.key.effect_key(&call.id);
                let records: Vec<ToolRecord> = (run.records.iter())
                    .filter(|r| r.key == key)
                    .cloned()
                    .collect();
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
