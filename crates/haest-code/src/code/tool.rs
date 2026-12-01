//! [`CodeTool`] as a tool: what the model reads about it, and one run.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use haest_core::{
    messages::ToolCall,
    run::{RecordError, Recorder, ToolRecord},
    tool::{
        JsonMap, OnResume, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_num,
        opt_str, req_str,
    },
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    BackgroundCode, CODE_TOOL_NAME, CodeTool,
    background::finished,
    bridge::Bridge,
    prompt::description,
    render::render_code_output,
    resume,
    signature::{Shapes, unlisted_section},
};
use crate::vm::{VmBeat, VmCaps, run_in_vm};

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
            self.background.as_ref().map(BackgroundCode::timeout),
        )
    }
    fn parameters(&self) -> Value {
        let most = self.caps.timeout.as_millis();
        let Some(background) = &self.background else {
            return json!({
                "type": "object",
                "properties": {
                    "code": {"type": "string", "description": "The program body; top-level await and return work"},
                    "description": {"type": "string", "description": "Short description of what the program does"},
                    "timeout": {"type": "number", "description": format!("Deadline in milliseconds, to stop it sooner (default and max {most})")}
                },
                "required": ["code"]
            });
        };
        let behind = background.timeout().as_millis();
        json!({
            "type": "object",
            "properties": {
                "code": {"type": "string", "description": "The program body; top-level await and return work"},
                "description": {"type": "string", "description": "Short description of what the program does"},
                "timeout": {"type": "number", "description": format!("Deadline in milliseconds, to stop it sooner (default and max {most}; {behind} in the background)")},
                "run_in_background": {"type": "boolean", "description": "Run it in the background: the call returns the program's id at once, and what it printed arrives as a message when it ends"}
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
        let keys: &[&str] = if self.background.is_some() {
            &["code", "description", "run_in_background"]
        } else {
            &["code", "description"]
        };
        (keys.iter())
            .filter_map(|&k| input.get(k).map(|v| (k.to_string(), v.clone())))
            .collect()
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let code = req_str(&input, "code")?;
        // Only a tool with a background reads the flag: without one it is a
        // field the tool does not name, as it always was.
        let background = match &self.background {
            Some(b) if opt_bool(&input, "run_in_background")? => Some(b),
            _ => None,
        };
        // The deadline (the caps', or a program's in the background) is the
        // default and the most; the model only shortens it, never below a
        // second (or the deadline, when shorter).
        let deadline = background.map_or(self.caps.timeout, BackgroundCode::timeout);
        let most = deadline.as_millis() as f64;
        let timeout_ms = opt_num(&input, "timeout")?
            .unwrap_or(most)
            .clamp(MIN_TIMEOUT_MS.min(deadline.as_millis()) as f64, most)
            as u64;
        if let Some(background) = background {
            let description = opt_str(&input, "description")?.map(String::from);
            return Ok(self.in_background(background, code, description, timeout_ms, ctx));
        }
        // The inner calls stop with the run, whichever way it ends.
        let inner = ctx.cancel().child_token();
        let _stop_inner = inner.clone().drop_guard();
        let bridge = self.bridge(ctx, inner, ctx.recorder(), true);
        let (out, _) = finish(code, &bridge, &self.caps, timeout_ms, ctx).await;
        Ok(out)
    }
}

impl CodeTool {
    /// A bridge for one run in `ctx`: the tools callable now, its inner
    /// calls stopped by `inner` and recorded with `recorder`, rows reported
    /// when `report` says so.
    fn bridge(
        &self,
        ctx: &ToolContext,
        inner: CancellationToken,
        recorder: Recorder,
        report: bool,
    ) -> Arc<Bridge> {
        let (tools, others) = self.callable_now();
        // A program that may only read runs again on resume: nothing to record.
        let record = if (&tools).into_iter().all(|t| t.read_only()) {
            Recorder::off()
        } else {
            recorder
        };
        let shapes = Shapes::of(&tools, others).with_unlisted(&self.unlisted);
        let max_calls = self.caps.max_calls;
        Bridge::new(tools, shapes, ctx, inner, max_calls, record, report)
    }

    /// Start `code` as a program in `background`: its id at once, or why
    /// not (the cap). It runs in a context of its own: the call's cwd,
    /// workspace, services and spill directory, but not its turn's stop,
    /// time left or wind-down; its own stop and deadline instead. Its inner
    /// calls report no rows (the call is answered); in a durable run they
    /// are recorded under the call as a foreground run's are.
    fn in_background(
        &self,
        background: &BackgroundCode,
        code: &str,
        description: Option<String>,
        timeout_ms: u64,
        ctx: &ToolContext,
    ) -> ToolOutput {
        let (seat, stop) = match background.start() {
            Ok(started) => started,
            Err(refused) => return ToolOutput::error(refused),
        };
        let id = seat.id().to_string();
        let mut own = ToolContext::new(ctx.cwd(), ctx.workspace().clone())
            .with_cancel(stop.clone())
            .with_services(ctx.services().clone());
        if let Some(call) = ctx.tool_call_id() {
            own = own.with_tool_call_id(call);
        }
        if let Some(dir) = ctx.spill_dir() {
            own = own.with_spill_dir(dir);
        }
        let inner = stop.child_token();
        // The program's own context, the call's record.
        let bridge = self.bridge(&own, inner.clone(), ctx.recorder(), false);
        let (caps, code, background) = (self.caps, code.to_string(), background.clone());
        tokio::spawn(async move {
            let _stop_inner = inner.drop_guard();
            let (out, seen) = finish(&code, &bridge, &caps, timeout_ms, &own).await;
            background.charge(out.cost_usd.unwrap_or(0.0));
            if stop.is_cancelled() {
                // Stopped (StopCode, the session's end): never delivered.
                return;
            }
            let mut text = finished(seat.id(), description.as_deref(), &out.content);
            if seen > 0 {
                text.push_str(&format!(
                    "\n[see() put up {seen} picture(s); none reaches you from the background: Read their files to look]"
                ));
            }
            background.deliver(seat, text);
        });
        ToolOutput::text(format!(
            "Code program {id} runs in the background: what it prints arrives as a message when it ends. StopCode stops it."
        ))
    }
}

/// Run `code` over `bridge` to its end, held to `caps` and `timeout_ms`, in
/// `ctx` (stopped by its cancel); the Code result, and how many pictures
/// see() put up.
async fn finish(
    code: &str,
    bridge: &Arc<Bridge>,
    caps: &VmCaps,
    timeout_ms: u64,
    ctx: &ToolContext,
) -> (ToolOutput, usize) {
    let spec = bridge
        .spec()
        .with_caps(caps.with_timeout(Duration::from_millis(timeout_ms)));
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
    let seen = tally.seen.len();
    let out = ToolOutput {
        content: render_code_output(&run, &tally, timeout_ms, ctx).await,
        is_error: run.error.is_some() || run.stopped.is_some(),
        sized: true,
        media: tally.seen,
        cost_usd: nonzero(tally.cost_usd),
        child_cost_usd: nonzero(tally.child_cost_usd),
        ..Default::default()
    };
    (out, seen)
}
