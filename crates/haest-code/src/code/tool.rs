//! [`CodeTool`] as a tool: what the model reads about it, and one run.

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    messages::ToolCall,
    run::{RecordError, Recorder, ToolRecord},
    tool::{
        JsonMap, OnResume, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_num, req_str,
    },
};
use serde_json::{Value, json};

use super::{
    CODE_TOOL_NAME, CodeTool,
    bridge::Bridge,
    prompt::description,
    render::render_code_output,
    resume,
    signature::{Shapes, unlisted_section},
};
use crate::vm::{VmBeat, run_in_vm};

/// The shortest deadline the model may ask for, in milliseconds.
const MIN_TIMEOUT_MS: u128 = 1_000;

/// A run longer than a second says how it is doing in haest's log, once a second -- a CPU loop included.
fn beat_line(ctx: &ToolContext, b: VmBeat) -> String {
    format!(
        "[code {}] running {}s: {} call(s), {} in flight, {} KB",
        ctx.tool_call_id().unwrap_or("-"),
        (b.elapsed_ms as f64 / 1000.0).round(),
        b.calls,
        b.inflight,
        (b.memory_bytes as f64 / 1024.0).round()
    )
}

#[async_trait]
impl Tool for CodeTool {
    fn name(&self) -> &str {
        CODE_TOOL_NAME
    }
    fn kind(&self) -> &str {
        "repl.exec"
    }
    fn description(&self) -> String {
        let (tools, _) = self.callable_now();
        let shapes = Shapes::of(&tools, Vec::new());
        let unlisted = if self.to_fit {
            shapes.unlisted_to_fit(&self.unlisted, self.catalog_tokens)
        } else {
            self.unlisted.clone()
        };
        let catalog = shapes.with_unlisted(&unlisted).catalog(self.catalog_tokens);
        let together: Vec<String> = (tools.iter())
            .filter(|t| !t.read_only() && t.runs_together())
            .map(|t| t.name().to_string())
            .collect();
        description(
            &catalog,
            &unlisted_section(&unlisted),
            &self.caps,
            &together,
        )
    }
    fn parameters(&self) -> Value {
        let most = self.caps.timeout.as_millis();
        json!({
            "type": "object",
            "properties": {
                "code": {"type": "string", "description": "The program body; top-level await and return work"},
                "description": {"type": "string", "description": "Short description of what the program does"},
                "timeout": {"type": "number", "description": format!("Deadline in milliseconds, to stop it sooner (default and max {most})")}
            },
            "required": ["code"]
        })
    }
    /// A program that may call only read-only tools changes nothing, so a
    /// resumed durable run runs it again ([`OnResume::Rerun`]); one that may
    /// call any other is answered as interrupted ([`OnResume::Report`]), so
    /// no inner call that already ran runs twice. Read per run, as the
    /// program's tools are.
    fn on_resume(&self) -> OnResume {
        let (tools, _) = self.callable_now();
        if tools.into_iter().all(|t| t.read_only()) {
            OnResume::Rerun
        } else {
            OnResume::Report
        }
    }
    /// A program that may write is not run again: the call is answered with
    /// what its records say, the inner calls that finished (ok or failed)
    /// and the ones with side effects that started and may have run, and
    /// that the program did not finish. One that may only read, and made no
    /// record, runs again ([`Self::on_resume`]).
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        if records.is_empty() && self.on_resume() == OnResume::Rerun {
            return Ok(ResumeCall::Rerun);
        }
        let told = resume::cut_off(&resume::read(records)?);
        Ok(ResumeCall::Answer(ToolOutput::error(told)))
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        ["code", "description"]
            .into_iter()
            .filter_map(|k| input.get(k).map(|v| (k.to_string(), v.clone())))
            .collect()
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let code = req_str(&input, "code")?;
        // The caps' deadline is the default and the most; the model only
        // shortens it, never below a second (or the caps', when shorter).
        let most = self.caps.timeout.as_millis() as f64;
        let timeout_ms = opt_num(&input, "timeout")?.unwrap_or(most).clamp(
            MIN_TIMEOUT_MS.min(self.caps.timeout.as_millis()) as f64,
            most,
        ) as u64;
        let (tools, others) = self.callable_now();
        // The inner calls stop with the run, whichever way it ends.
        let inner = ctx.cancel().child_token();
        let _stop_inner = inner.clone().drop_guard();
        // A program that may only read runs again on resume: nothing to record.
        let record = if (&tools).into_iter().all(|t| t.read_only()) {
            Recorder::off()
        } else {
            ctx.recorder()
        };
        let shapes = Shapes::of(&tools, others).with_unlisted(&self.unlisted);
        let bridge = Bridge::new(tools, shapes, ctx, inner, self.caps.max_calls, record);
        let caps = self.caps.with_timeout(Duration::from_millis(timeout_ms));
        let spec = bridge.spec().with_caps(caps);
        let beat = |b: VmBeat| ctx.services().debug(&beat_line(ctx, b));
        let mut run = run_in_vm(code, &spec, ctx.cancel(), beat).await;
        // A tool called as a global (`Glob(...)`) is told how to call it.
        if let Some(hint) = run
            .error
            .as_deref()
            .and_then(|e| bridge.shapes().not_defined(e, code))
        {
            run.error = Some(hint);
        }
        if run.killed {
            ctx.services().debug(&format!(
                "[code {}] did not stop when asked; its engine was abandoned",
                ctx.tool_call_id().unwrap_or("-")
            ));
        }
        let tally = std::mem::take(&mut *bridge.tally());
        let nonzero = |v: f64| (v != 0.0).then_some(v);
        Ok(ToolOutput {
            content: render_code_output(&run, &tally, timeout_ms, ctx).await,
            is_error: run.error.is_some() || run.stopped.is_some(),
            sized: true,
            media: tally.seen,
            cost_usd: nonzero(tally.cost_usd),
            child_cost_usd: nonzero(tally.child_cost_usd),
            ..Default::default()
        })
    }
}
