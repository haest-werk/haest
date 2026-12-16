//! [`CodeTool`] as a tool: what the model reads about it, and one run.

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use haest_core::{
    __private::{KeptRecords, keep_records},
    messages::ToolCall,
    run::{RecordError, Recorder, RunStoreRef, ToolRecord},
    tool::{
        JsonMap, OnResume, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_num,
        opt_str, req_str,
    },
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{
    AdoptedPrograms, BackgroundCode, CODE_TOOL_NAME, CodeTool,
    background::{Ended, Seat, Stops, started_text},
    bridge::{Bridge, BridgeOpts},
    prompt::description,
    render::{Limit, render_code_output},
    replay::{Replay, on_record},
    resume::{self, Inner},
    signature::{Shapes, unlisted_section},
};
use crate::vm::{VmBeat, VmCaps, VmStop, run_in_vm};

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
    /// A program that may only read, and made no record, runs again
    /// ([`Self::on_resume`]). So does one each of whose recorded calls was
    /// a read or ran beside the others (a subagent's): from the start, each
    /// call matched against its record. A program started in
    /// the background is answered as it was ([`Self::adopt`] takes it on).
    /// Any other is not run again: the call is answered with what its
    /// records say, the inner calls that finished (ok or failed) and the
    /// ones with side effects that started and may have run, and that the
    /// program did not finish.
    fn on_resume_call(
        &self,
        call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let own = own_records(records, &call.id);
        if own.is_empty() && self.on_resume() == OnResume::Rerun {
            return Ok(ResumeCall::Rerun);
        }
        let told = resume::read(&own)?;
        let behind = told.iter().find_map(|r| match r {
            Inner::Background { program, .. } => Some(program),
            _ => None,
        });
        if let Some(program) = behind {
            return Ok(ResumeCall::Answer(ToolOutput::text(started_text(program))));
        }
        if self.replays(&call.id, &told, records) {
            return Ok(ResumeCall::Rerun);
        }
        Ok(ResumeCall::Answer(ToolOutput::error(resume::cut_off(
            &told,
        ))))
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
            let run = Behind {
                code: code.to_string(),
                description,
                timeout_ms,
            };
            return Ok(self.in_background(background, run, ctx).await);
        }
        // The program and its inner calls stop with the run, whichever way
        // it ends, or where a resumed one goes another way.
        let stop = ctx.cancel().child_token();
        let _stop = stop.clone().drop_guard();
        // Cancelled first where the program's stop is final (its deadline,
        // a replay that went another way): the turn's own stop may be a
        // suspend, and says nothing.
        let stops = Stops {
            token: stop.clone(),
            for_good: CancellationToken::new(),
        };
        // EXPERIMENTAL, a durable run: what the program and its calls
        // record is kept at hand as well, for the question below.
        let (ctx, kept) = &keep_records(ctx);
        let replay = match self.replay_of(ctx, &stops) {
            Ok(replay) => replay,
            Err(e) => return Ok(ToolOutput::error(e)),
        };
        let bridge = self.bridge(ctx, stops, true, replay);
        let timeout = (timeout_ms, Limit::Asked);
        let ran = finish(code, &bridge, &self.caps, timeout, ctx, &stop).await;
        // EXPERIMENTAL, a durable run: a program the turn's stop cut off,
        // which a resume would run again, asks to stay open: the question
        // a resume asks of its records ([`Self::replays`]), asked of the
        // same records now. The loop leaves it open only when the turn was
        // suspended, and the resume then runs it again as after a kill;
        // the human's interrupt still answers it. Any other program is
        // answered here, with what it printed and what it spent.
        let cut = ran.stopped == Some(VmStop::Interrupted) && ctx.cancel().is_cancelled();
        let diverged = bridge.replay().is_some_and(Replay::diverged);
        let open = cut && !diverged && ctx.recorder().is_on() && self.replays_now(ctx, kept);
        Ok(answer(&bridge, ran.out).with_open_if_suspended(open))
    }
}

/// The records among `records` that call `id` wrote itself.
fn own_records(records: &[ToolRecord], id: &str) -> Vec<ToolRecord> {
    let own = records.iter().filter(|r| r.call_id == id);
    own.cloned().collect()
}

/// How a run ended ([`finish`]).
struct Ran {
    /// The Code result.
    out: ToolOutput,
    /// How many pictures see() put up.
    seen: usize,
    /// What stopped it, if anything did.
    stopped: Option<VmStop>,
}

/// A program to run in the background, as its call gave it.
struct Behind {
    code: String,
    description: Option<String>,
    timeout_ms: u64,
}

/// The answer to a run over `bridge` that ended with `out`: what the
/// program's calls did, when it was run again on resume and went another
/// way.
fn answer(bridge: &Bridge, out: ToolOutput) -> ToolOutput {
    match bridge.replay() {
        Some(replay) if replay.diverged() => ToolOutput {
            content: replay.answer(),
            is_error: true,
            ..out
        },
        _ => out,
    }
}

impl CodeTool {
    /// A bridge for one run in `ctx`: the tools callable now, its inner
    /// calls stopped by `stops` and recorded where `ctx`'s call records,
    /// rows reported when `report` says so, run again as `replay` says.
    fn bridge(
        &self,
        ctx: &ToolContext,
        stops: Stops,
        report: bool,
        replay: Option<Replay>,
    ) -> Arc<Bridge> {
        let (tools, others) = self.callable_now();
        // A program that may only read runs again on resume: nothing to record.
        let record = if (&tools).into_iter().all(|t| t.read_only()) {
            Recorder::off()
        } else {
            ctx.recorder()
        };
        let shapes = Shapes::of(&tools, others).with_unlisted(&self.unlisted);
        let opts = BridgeOpts {
            cancel: stops.token,
            for_good: stops.for_good,
            max_calls: self.caps.max_calls,
            record,
            report,
            replay,
        };
        Bridge::new(tools, shapes, ctx, opts)
    }

    /// Whether a program whose call `id` recorded `told` runs again on
    /// resume: each call it made has its input's hash on record, and its
    /// tool is still callable and only reads, or runs beside the others
    /// and can answer the call, go on with it or run it again from what the
    /// call itself recorded (`records`: a subagent's own records tell where
    /// it got to). One call a tool can only report (a message sent) and the
    /// program is not run again: asked here, before anything goes on, so
    /// no replay stops at it after a subagent before it has gone on. Nor is
    /// one with a record a newer haest wrote ([`Inner::Newer`]): it may
    /// stand for a step with side effects.
    ///
    /// The one check, asked twice of the same records: by a resume
    /// ([`Self::on_resume_call`], [`Self::adopt`]), and at a suspend, to
    /// learn whether to leave the call open for one ([`Self::replays_now`]).
    fn replays(&self, id: &str, told: &[Inner], records: &[ToolRecord]) -> bool {
        if told.contains(&Inner::Newer) {
            return false;
        }
        let (tools, _) = self.callable_now();
        let again = |(n, c): (&usize, &resume::Told)| {
            let Some(tool) = (&tools).into_iter().find(|t| t.name() == c.name) else {
                return false;
            };
            if c.hash.is_none() || !(tool.read_only() || tool.runs_together()) {
                return false;
            }
            if tool.read_only() {
                return true;
            }
            // Its input is not on record: its tool is asked with its id,
            // its name and what it recorded.
            let call = ToolCall {
                id: format!("{id}.{n}"),
                name: c.name.clone(),
                input: JsonMap::new(),
            };
            let own = own_records(records, &call.id);
            on_record(tool.as_ref(), &call, own, c.fared).is_ok()
        };
        resume::calls(told).iter().all(again)
    }

    /// Whether a resume would run again the program of `ctx`'s call, stopped
    /// now: [`Self::replays`] over the records a resume would hand the call,
    /// the ones a resumed run of it was handed
    /// ([`ToolContext::resumed_records`]) and then the ones it and its
    /// inner calls wrote since (`kept`). False when one does not read: the
    /// call is answered.
    fn replays_now(&self, ctx: &ToolContext, kept: &KeptRecords) -> bool {
        let Some(id) = ctx.tool_call_id() else {
            return false;
        };
        let mut records = ctx.resumed_records().to_vec();
        records.extend(kept.records());
        resume::read(&own_records(&records, id)).is_ok_and(|told| self.replays(id, &told, &records))
    }

    /// The replay a resumed run of a cut-off program is
    /// ([`Self::on_resume_call`]), stopped by `stops`, for good, where it
    /// goes another way; None on a first run, or with nothing on record.
    fn replay_of(&self, ctx: &ToolContext, stops: &Stops) -> Result<Option<Replay>, String> {
        let (Some(id), true) = (ctx.tool_call_id(), ctx.resumed()) else {
            return Ok(None);
        };
        let records = ctx.resumed_records();
        if !records.iter().any(|r| r.call_id == id) {
            return Ok(None);
        }
        Replay::of(id, records, stops.token.clone(), stops.for_good.clone())
            .map(Some)
            .map_err(|e| unreadable(&e))
    }

    /// Start `run` as a program in `background`: its id at once, or why not
    /// (the cap, or its record did not land). It runs in a context of its
    /// own ([`own_context`]); in a durable run it is on record before it
    /// starts, for a resume to take it on ([`Self::adopt`]).
    async fn in_background(
        &self,
        background: &BackgroundCode,
        run: Behind,
        ctx: &ToolContext,
    ) -> ToolOutput {
        let (seat, stops) = match background.start(ctx.recorder()) {
            Ok(started) => started,
            Err(refused) => return ToolOutput::error(refused),
        };
        let id = seat.id().to_string();
        let record = ctx.recorder();
        if let (Some(key), true) = (ctx.run_key(), record.is_on()) {
            let started = Inner::Background {
                program: id.clone(),
                run: key.clone(),
                code: run.code.clone(),
                description: run.description.clone(),
                timeout_ms: run.timeout_ms,
            };
            if let Err(e) = record.record(&started).await {
                return ToolOutput::error(format!(
                    "Not run: its record could not be saved first ({}).",
                    haest_core::error::report(&e)
                ));
            }
        }
        let own = own_context(ctx, &stops.token);
        // A first run has no records to read: nothing fails here.
        let _ = self.run_behind(background, seat, stops, run, own, None);
        ToolOutput::text(started_text(&id))
    }

    /// EXPERIMENTAL: take on the programs in the background that a durable
    /// run's process left (`records`: the tool records of every run of the
    /// conversation, kept in `store`), each one that started there and is
    /// not done with (stopped for good, or its result taken in), under its
    /// id:
    ///
    /// - One still running at the stop runs again, in a context of its own
    ///   made from `ctx` (its cwd, workspace, services and spill
    ///   directory): from the start, each call matched against its records
    ///   as a resumed foreground program's is ([`Self::on_resume_call`]), a
    ///   subagent that finished answering from its record, one cut off
    ///   going on from its own run.
    /// - One that had ended (its result delivered, and not taken in) is not
    ///   run: the result on record is handed on again.
    /// - One whose calls cannot be matched (it wrote) is not run either:
    ///   what its records say is handed on as its result.
    ///
    /// No new program gets an id an earlier one had, and one taken on
    /// already is left alone. Returns which went which way
    /// ([`AdoptedPrograms`]): only the ones in `running` run. Nothing
    /// without a [`BackgroundCode`].
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime: each program runs on a task of its own.
    pub fn adopt(
        &self,
        records: &[ToolRecord],
        store: &RunStoreRef,
        ctx: &ToolContext,
    ) -> AdoptedPrograms {
        let mut adopted = AdoptedPrograms::default();
        let Some(background) = &self.background else {
            return adopted;
        };
        let found = resume::behind(records);
        background.reserve(found.iter().map(|b| b.program.as_str()));
        for b in found.into_iter().filter(|b| !b.ended) {
            let call = (ctx.clone())
                .with_durable_run(b.run.clone(), store.clone())
                .with_tool_call_id(&b.call_id);
            let Some((seat, stops)) = background.again(&b.program, call.recorder()) else {
                continue;
            };
            let id = b.program;
            if let Some(text) = b.done {
                background.hand_on(seat, text);
                adopted.ended.push(id);
                continue;
            }
            let mine = haest_core::run::call_records(records, &b.run, &b.call_id);
            let own = own_records(&mine, &b.call_id);
            let run = Behind {
                code: b.code,
                description: b.description,
                timeout_ms: b.timeout_ms,
            };
            let described = run.description.clone();
            let ran = match resume::read(&own) {
                Ok(told) if self.replays(&b.call_id, &told, &mine) => {
                    let own = own_context(&call, &stops.token);
                    self.run_behind(background, seat, stops, run, own, Some(mine))
                }
                // Not run again: what its records say is its result.
                Ok(told) => Err((seat, resume::cut_off(&told))),
                Err(e) => Err((seat, unreadable(&e))),
            };
            match ran {
                Ok(()) => adopted.running.push(id),
                Err((seat, why)) => {
                    let told = Ended::CutShort.notice(&id, described.as_deref(), &why);
                    background.deliver_noted(seat, told);
                    adopted.cut.push(id);
                }
            }
        }
        adopted
    }

    /// Run `run` on its task as program `seat` of `background`, in `own`
    /// (stopped by `stops`), its result delivered when it ends on its own:
    /// run again over `records` (its call's and its inner calls') when it
    /// is taken on at a resume. Its inner calls report no rows (the call
    /// is answered); in a durable run they are recorded under the call as a
    /// foreground run's are.
    ///
    /// # Errors
    ///
    /// `records` that do not read: the seat back, and why. Nothing runs.
    fn run_behind(
        &self,
        background: &BackgroundCode,
        seat: Seat,
        stops: Stops,
        run: Behind,
        own: ToolContext,
        records: Option<Vec<ToolRecord>>,
    ) -> Result<(), (Seat, String)> {
        // The program and its inner calls stop with it, or where a resumed
        // one goes another way: that one's result is still delivered.
        let halt = stops.token.child_token();
        let inner = Stops {
            token: halt.clone(),
            for_good: stops.for_good.clone(),
        };
        let replay = match (records, own.tool_call_id()) {
            (Some(records), Some(id)) => {
                match Replay::of(id, &records, halt.clone(), stops.for_good.clone()) {
                    Ok(replay) => Some(replay),
                    Err(e) => return Err((seat, unreadable(&e))),
                }
            }
            _ => None,
        };
        let bridge = self.bridge(&own, inner, false, replay);
        let (caps, background, stop) = (self.caps, background.clone(), stops.token);
        // At the most a program in the background may have, it cannot be
        // told to pass a larger timeout.
        let limit = if u128::from(run.timeout_ms) >= background.timeout().as_millis() {
            Limit::Most
        } else {
            Limit::Asked
        };
        tokio::spawn(async move {
            let _halt = halt.clone().drop_guard();
            let timeout = (run.timeout_ms, limit);
            let ran = finish(&run.code, &bridge, &caps, timeout, &own, &halt).await;
            let Ran { out, seen, stopped } = ran;
            background.charge(out.cost_usd.unwrap_or(0.0));
            if stop.is_cancelled() {
                // Stopped (StopCode, the session's end): never delivered.
                // `deliver` asks again under the table's lock.
                return;
            }
            let out = answer(&bridge, out);
            let diverged = bridge.replay().is_some_and(Replay::diverged);
            // Headed as it ended: stopped before its end, thrown, or done.
            let ended = if diverged || stopped.is_some() {
                Ended::CutShort
            } else if out.is_error {
                Ended::Failed
            } else {
                Ended::Finished
            };
            let mut text = ended.notice(seat.id(), run.description.as_deref(), &out.content);
            if seen > 0 {
                text.push_str(&format!(
                    "\n[see() put up {seen} picture(s); none reaches you from the background: Read their files to look]"
                ));
            }
            background.deliver(seat, text).await;
        });
        Ok(())
    }
}

/// Why a program is not run again: one of its records does not read.
fn unreadable(e: &RecordError) -> String {
    format!("Interrupted: its saved state could not be read ({e}).")
}

/// A program's own context in the background: the call's cwd, workspace,
/// services, spill directory, durable run, id and subagent, but not its
/// turn's stop, time left or wind-down; its own `stop` instead.
fn own_context(ctx: &ToolContext, stop: &CancellationToken) -> ToolContext {
    let mut own = ToolContext::new(ctx.cwd(), ctx.workspace().clone())
        .with_cancel(stop.clone())
        .with_services(ctx.services().clone())
        .with_durable_run_of(ctx);
    if let Some(call) = ctx.tool_call_id() {
        own = own.with_tool_call_id(call);
    }
    if let Some(subagent) = ctx.subagent() {
        own = own.with_subagent(subagent);
    }
    if let Some(dir) = ctx.spill_dir() {
        own = own.with_spill_dir(dir);
    }
    own
}

/// Run `code` over `bridge` to its end, held to `caps` and `timeout` (in
/// milliseconds, and whether more could have been asked for), in `ctx`,
/// stopped by `stop`: the Code result, how many pictures see() put up, and
/// what stopped it.
async fn finish(
    code: &str,
    bridge: &Arc<Bridge>,
    caps: &VmCaps,
    timeout: (u64, Limit),
    ctx: &ToolContext,
    stop: &CancellationToken,
) -> Ran {
    let (timeout_ms, _) = timeout;
    let spec = bridge
        .spec()
        .with_caps(caps.with_timeout(Duration::from_millis(timeout_ms)));
    let beat = |b: VmBeat| ctx.services().debug(&beat_line(ctx, b));
    let mut run = run_in_vm(code, &spec, stop, beat).await;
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
    let mut tally = std::mem::take(&mut *bridge.tally());
    // A program run again on resume that got to its end (returned or
    // threw) says which calls it had made it did not make again. One that
    // went another way lists them all instead, and one that was itself
    // stopped did not choose to leave any out: its stop line says enough.
    tally.resumed = (bridge.replay())
        .filter(|replay| run.stopped.is_none() && !replay.diverged())
        .and_then(Replay::unmade);
    let nonzero = |v: f64| (v != 0.0).then_some(v);
    let seen = tally.seen.len();
    let out = ToolOutput {
        content: render_code_output(&run, &tally, timeout, ctx).await,
        is_error: run.error.is_some() || run.stopped.is_some(),
        sized: true,
        media: tally.seen,
        cost_usd: nonzero(tally.cost_usd),
        child_cost_usd: nonzero(tally.child_cost_usd),
        ..Default::default()
    };
    Ran {
        out,
        seen,
        stopped: run.stopped,
    }
}
