//! haest's side of one Code run ([`super::CodeTool`]): what the guest's
//! `tools.X()` and `see()` reach. Each inner call goes through the gate, is counted
//! against the cap, runs through haest-core's tool execution (error results and
//! canonical envelopes exactly as in the loop, but NO spill: the program gets a
//! big result whole and filters it, which is why Code exists), has its spend folded in, and
//! is REPORTED as a start / end pair ([`ToolServices::on_inner_call`]) so the
//! transcript shows it as a row of its own -- the "transparent wrapper" Claude
//! Code's REPL tool used, adapted: the Code row stays, its calls appear beneath it.

use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use haest_core::{
    __private::{ToolIndex, add_cost, run_unspilled},
    ToolRef, Tools,
    messages::{MediaPart, ToolCall},
    run::Recorder,
    tool::{JsonMap, Tool, ToolContext, ToolOutput, ToolServicesRef},
};
use serde_json::Value;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{
    render::{CallRecord, PartialCall},
    replay::{Replay, Step},
    report::InnerRow,
    resume::{Inner, call_hash, input_keys},
    signature::Shapes,
};
use crate::{
    call_gate::{CallGate, Pass},
    vm::{VmSpec, VmStop},
};

mod see;

/// The most tool calls one Code run may make unless its caps say otherwise
/// ([`VmCaps::max_calls`](crate::VmCaps::max_calls)): 300, room for a program
/// that reads a few hundred files one call each. A call past the cap throws
/// in the program, telling it to return what it has.
pub const MAX_CALLS: usize = 300;
/// Pictures one run may put in front of the model with `see()` (Claude Code's REPL: 4 a result).
pub const MAX_SEEN: usize = 4;
const READ_CONCURRENCY: usize = 8;
/// How long the calls that run beside the others (a subagent's) have to
/// end once a cut-off run has told them to stop, before they are dropped
/// and what they spent is not on the Code call: 2 seconds.
const CUT_GRACE: Duration = Duration::from_secs(2);
/// What a call answers that got its turn only after its run was stopped.
const NOT_STARTED: &str = "Not run: the program was stopped first.";

#[derive(Default)]
pub(crate) struct Tally {
    pub calls: Vec<CallRecord>,
    /// Calls the cap refused: they never ran. A program that settles its
    /// calls together never sees their throw, so the result counts them.
    pub refused: usize,
    /// Calls that handed the program only part of their data.
    pub partial: Vec<PartialCall>,
    pub cost_usd: f64,
    pub child_cost_usd: f64,
    pub seen: Vec<MediaPart>,
    /// Pictures promised to a see() still reading them: counted against the
    /// cap with `seen`, so two calls at once cannot pass it together.
    pub held: usize,
    pub notes: Vec<String>,
    /// haest's own line for a program run again on resume that did not
    /// make again every call it had made ([`Replay::unmade`]).
    pub resumed: Option<String>,
}

/// A run's tally. Its lock is held only for the sums, never across an await
/// or a tool's code, so a poisoned one is a bug here.
fn lock_tally(tally: &Mutex<Tally>) -> MutexGuard<'_, Tally> {
    tally.lock().expect("the Code run's tally lock poisoned")
}

pub(crate) struct Bridge {
    tools: ToolIndex,
    /// What the program reads about each tool: `describe()`, the refusals.
    shapes: Arc<Shapes>,
    /// The context every inner call runs in: the Code call's cwd, workspace and
    /// spill directory, cancelled when the run ends.
    inner: ToolContext,
    /// The same, inside the Code call's durable run (when it is in one):
    /// for the calls that run beside the others though they have side
    /// effects (a subagent's), each under its own id, so a resume finds
    /// what it recorded ([`Replay`]).
    durable: ToolContext,
    parent_id: String,
    /// Inner calls are reported only inside the loop, where there is a call to hang them under.
    report: Option<ToolServicesRef>,
    gate: CallGate,
    /// The most calls this run may make.
    max_calls: usize,
    tally: Mutex<Tally>,
    /// Where the Code call records its inner calls in a durable run (off in
    /// any other, and for a program that may only read: it runs again).
    record: Recorder,
    /// A cut-off program run again on resume.
    replay: Option<Replay>,
    /// The program made a call with side effects that does not run beside
    /// the others (a write): a resume would not run it again.
    wrote: AtomicBool,
    /// How many calls that run beside the others though they have side
    /// effects (a subagent's) are running now: through the gate, started.
    beside: AtomicUsize,
    /// Cancelled where the run's stop is final ([`BridgeOpts::for_good`]).
    for_good: CancellationToken,
    /// When the run's context was made, and the turn time it had left then:
    /// each call is told what is left when it is made.
    started: Instant,
    turn_left: Option<Duration>,
}

/// How one run's bridge works, beside the tools and the context it runs in.
pub(super) struct BridgeOpts {
    /// Stops every inner call: the run ended.
    pub cancel: CancellationToken,
    /// Cancelled before `cancel` where the run's stop is final: nothing
    /// goes on with its calls later ([`ToolContext::final_stop`]).
    pub for_good: CancellationToken,
    /// The most calls this run may make.
    pub max_calls: usize,
    /// Where it records its inner calls.
    pub record: Recorder,
    /// The inner calls are reported as rows under the Code call (when it
    /// has an id); a program in the background reports none, its call long
    /// answered.
    pub report: bool,
    /// A cut-off program run again on resume.
    pub replay: Option<Replay>,
}

impl Bridge {
    /// A bridge to `callable`, which `shapes` describes, for a run in `ctx`
    /// (the Code call's, or a program's own in the background: the durable
    /// run it is in, if any).
    pub(super) fn new(
        callable: Tools,
        shapes: Shapes,
        ctx: &ToolContext,
        opts: BridgeOpts,
    ) -> Arc<Self> {
        let shapes = Arc::new(shapes);
        let tools = ToolIndex::new(callable);
        // A tool Code calls winds down with the turn that called Code, and
        // knows a program called it: its result is data the program
        // filters, so the caps that keep the model's context small are
        // lifted. Only a call that runs beside the others is in the
        // durable run (its id is its number in the program).
        let mut inner = ToolContext::new(ctx.cwd(), ctx.workspace().clone())
            .with_cancel(opts.cancel)
            .with_wind_down(ctx.wind_down().clone())
            .with_program(true);
        if let Some(dir) = ctx.spill_dir() {
            inner = inner.with_spill_dir(dir);
        }
        let durable = (inner.clone())
            .with_durable_run_of(ctx)
            .with_final_stop(opts.for_good.clone());
        let report = opts.report && ctx.tool_call_id().is_some();
        Arc::new(Self {
            tools,
            shapes,
            inner,
            durable,
            parent_id: ctx
                .tool_call_id()
                .map(String::from)
                .unwrap_or_else(|| "code".into()),
            report: report.then(|| ctx.services().clone()),
            gate: CallGate::new(READ_CONCURRENCY),
            max_calls: opts.max_calls,
            tally: Mutex::default(),
            record: opts.record,
            replay: opts.replay,
            wrote: AtomicBool::new(false),
            beside: AtomicUsize::new(0),
            for_good: opts.for_good,
            started: Instant::now(),
            turn_left: ctx.turn_time_left(),
        })
    }

    /// The run was cut off (`why`) with calls still running: every inner
    /// call is told to stop, and the ones that run beside the others though
    /// they have side effects (a subagent's) and are running now get
    /// [`CUT_GRACE`] to end, so what they spent until then is on the Code
    /// call. Asked again as each call ends: with none of those left
    /// running, every other call is dropped. A call that was still waiting
    /// for its turn (a write behind a subagent) never starts
    /// ([`Self::invoke`]). A stop that did not come from outside (the
    /// program's deadline, an engine that failed) is final: no resume goes
    /// on with the program, so none goes on with its calls.
    fn cut(&self, why: Option<VmStop>) -> Duration {
        if why != Some(VmStop::Interrupted) {
            self.for_good.cancel();
        }
        self.inner.cancel().cancel();
        if self.beside.load(Ordering::SeqCst) > 0 {
            CUT_GRACE
        } else {
            Duration::ZERO
        }
    }

    /// The replay this run is, when a resume runs a cut-off program again.
    pub(super) fn replay(&self) -> Option<&Replay> {
        self.replay.as_ref()
    }

    /// Whether a resume would run this program again, by the calls it has
    /// made so far: each was a read or ran beside the others, the test
    /// [`CodeTool`](super::CodeTool) makes of a cut-off program's records.
    pub(super) fn replays(&self) -> bool {
        !self.wrote.load(Ordering::SeqCst)
    }

    /// What the program reads about the tools it may call.
    pub(super) fn shapes(&self) -> &Shapes {
        &self.shapes
    }

    /// What the run has done so far.
    pub(super) fn tally(&self) -> MutexGuard<'_, Tally> {
        lock_tally(&self.tally)
    }

    /// The tool and this call's number, or why it may not run (a name outside the policy, the cap).
    fn admit(&self, name: &str) -> Result<(ToolRef, usize), String> {
        let tool = self
            .tools
            .get(name)
            .cloned()
            .ok_or_else(|| self.shapes.refuse(name))?;
        let mut tally = self.tally();
        if tally.calls.len() >= self.max_calls {
            tally.refused += 1;
            return Err(format!(
                "Code may make at most {} tool calls per run. Return what you have, or split the work.",
                self.max_calls
            ));
        }
        // Not failed until it threw: a call a stop cuts off threw nothing.
        tally.calls.push(CallRecord {
            name: name.to_string(),
            failed: false,
        });
        Ok((tool, tally.calls.len()))
    }

    /// Run one inner call: gated, capped, charged, reported. Err only for a call that never ran.
    async fn invoke(&self, name: &str, input: JsonMap) -> Result<ToolOutput, String> {
        let (tool, at) = self.admit(name)?;
        let mut call = ToolCall {
            id: format!("{}.{at}", self.parent_id),
            name: name.to_string(),
            input,
        };
        let writes = !tool.read_only();
        // A call with side effects that runs together (a subagent) is still
        // on record before it starts: only whether it waits changes.
        let pass = Pass::of(tool.as_ref());
        // A call's number in the records is its place in the run. A resumed
        // program's call is one it made before (it takes that one's number
        // and id), a new one, or the program went another way and stops
        // here.
        let (n, step) = match &self.replay {
            Some(replay) => {
                let (n, step) = replay.step(&mut call, tool.as_ref());
                (n, Some(step))
            }
            None => (at, None),
        };
        if let Some(Step::Diverged) = step {
            return Err("Stopped: on resume this program no longer made the calls it had made before the stop.".into());
        }
        if pass == Pass::Alone {
            self.wrote.store(true, Ordering::SeqCst);
        }
        let row = self
            .report
            .as_ref()
            .map(|services| InnerRow::start(services.clone(), &self.parent_id, &call));
        let mut ctx = if pass == Pass::Beside {
            self.durable.clone()
        } else {
            self.inner.clone()
        }
        .with_tool_call_id(call.id.clone());
        // The turn time left now, not when the program started: a
        // subagent's budget is fitted to it.
        if let Some(left) = self.turn_left {
            ctx = ctx.with_turn_time_left(left.saturating_sub(self.started.elapsed()));
        }
        let (keys, hash) = if self.record.is_on() {
            (input_keys(&call.input), Some(call_hash(&call.input)))
        } else {
            (Vec::new(), None)
        };
        let answered = match step {
            Some(Step::Answer(out)) => Some(out),
            Some(Step::Resume(records)) => {
                ctx = ctx.with_resumed_records(records);
                None
            }
            _ => None,
        };
        let run = async {
            // Through the gate only after the run's stop (it waited for a
            // call the stop has now ended): it does not start, and nothing
            // of it is on record.
            if self.inner.cancel().is_cancelled() {
                return None;
            }
            if let Some(out) = answered {
                return Some(out);
            }
            // In a durable run, a call with side effects is on record before
            // it starts: a resume then knows it may have run. One whose
            // record did not land does not run.
            if writes {
                let start = Inner::Start {
                    n,
                    name: name.to_string(),
                    keys: keys.clone(),
                    hash: hash.clone(),
                };
                if let Err(e) = self.record.record(&start).await {
                    return Some(ToolOutput::error(format!(
                        "Not run: its record could not be saved first ({}).",
                        haest_core::error::report(&e)
                    )));
                }
            }
            // Counted only while it runs: a cut gives its time to the calls
            // beside the others that are running, not to one still waiting.
            let beside = usize::from(pass == Pass::Beside);
            self.beside.fetch_add(beside, Ordering::SeqCst);
            let out = run_unspilled(&self.tools, &call, &ctx).await;
            self.beside.fetch_sub(beside, Ordering::SeqCst);
            Some(out)
        };
        let Some(out) = self.gate.run(pass, run).await else {
            if let Some(row) = row {
                row.end(&ToolOutput::error(NOT_STARTED));
            }
            return Err(NOT_STARTED.into());
        };
        if let Some(row) = row {
            row.end(&out);
        }
        // A call that ended only after the run's stop was cut off, whatever
        // it answered its stop with (an error, a text as a stopped
        // subagent's, a value): it neither finished nor failed, and threw
        // nothing the program saw. It may have run, and with no end on
        // record a resume reads it so.
        let cut = self.inner.cancel().is_cancelled();
        if !cut {
            let end = Inner::End {
                n,
                name: name.to_string(),
                keys,
                ok: !out.is_error,
                hash,
            };
            self.recorded(self.record.note(&end).map(|_| ()));
            if let Some(replay) = &self.replay {
                replay.ended(end);
            }
        }
        let mut tally = self.tally();
        // A cost that is no real amount is no price: it neither lowers the
        // others nor makes the sum a NaN (or an `inf`) the loop then counts
        // as none.
        tally.cost_usd = add_cost(tally.cost_usd, out.cost_usd);
        tally.child_cost_usd = add_cost(tally.child_cost_usd, out.child_cost_usd);
        // Failed means it threw in the program: a failed call that resolves
        // to its value (Bash's non-zero exit) is data the program reads.
        tally.calls[at - 1].failed =
            !cut && out.is_error && value_of(tool.as_ref(), &out).is_none();
        Ok(out)
    }

    /// A note of a call's end that could not be written is said in haest's
    /// log: the call ran, and its end is only worth knowing.
    fn recorded(&self, written: Result<(), haest_core::run::RecordError>) {
        if let (Err(e), Some(services)) = (written, &self.report) {
            services.debug(&format!(
                "[code {}] an inner call was not recorded: {e}",
                self.parent_id
            ));
        }
    }

    /// What `tools.<name>(args)` resolves to, as the guest decodes it
    /// ([`GUEST_API`]): `j` and the JSON of the tool's structured value, or
    /// `t` and its text. Err (the guest's promise rejects) for a call that
    /// failed with no value to hand back.
    ///
    /// A tool with an output schema whose output carries a value resolves to
    /// it, a failed call's too (Bash's non-zero exit: the program reads
    /// `exitCode`); any other answer is the text, as a direct call's. A value
    /// that says it is partial (`truncated: true`) is counted for the
    /// result's partial line: a field the program may never read.
    async fn call(&self, name: &str, args_json: &str) -> Result<String, String> {
        let shape = self.shapes.get(name);
        let input = match serde_json::from_str::<Value>(args_json) {
            Ok(Value::Object(m)) => m,
            // Told as the call that works; a name no tool has is unknown first.
            _ => {
                return Err(match shape {
                    Some(shape) => format!("{}() takes one object: its input", shape.called()),
                    None => self.shapes.refuse(name),
                });
            }
        };
        // An input that does not fit never runs, and does not count.
        if let Some(shape) = shape
            && let Err(wrong) = shape.fit(&input)
        {
            return Err(format!("{wrong}\nExpected: {}", shape.line()));
        }
        let out = self.invoke(name, input).await?;
        let tool = self.tools.get(name);
        if let Some(value) = tool.and_then(|t| value_of(t.as_ref(), &out)) {
            self.tally().partial.extend(PartialCall::of(name, value));
            return Ok(format!("j{value}"));
        }
        if out.is_error {
            return Err(out.content);
        }
        let dropped = if out.media.is_empty() {
            String::new()
        } else {
            format!(
                "\n[{} image/PDF part(s) not shown to the model -- pass the path to see() to look at it]",
                out.media.len()
            )
        };
        Ok(format!("t{}{dropped}", out.content))
    }

    /// The guest this bridge answers: its API, the callable names, describe()
    /// (answered on the engine's thread from the shapes, no round trip), and
    /// the two native functions.
    pub(super) fn spec(self: &Arc<Self>) -> VmSpec {
        let (me, also_me, shapes) = (self.clone(), self.clone(), self.shapes.clone());
        let cut = self.clone();
        VmSpec::new()
            .with_on_cut(move |why| cut.cut(why))
            .with_prelude(GUEST_API)
            .with_value("__names", self.shapes.names())
            .with_sync_fn("__describe", move |args| shapes.describe(arg(&args, 0)))
            .with_native_fn("__call", move |args| {
                let me = me.clone();
                async move { Ok(me.call(arg(&args, 0), arg(&args, 1)).await?) }
            })
            .with_native_fn("__see", move |args| {
                let me = also_me.clone();
                async move { Ok(me.see(arg(&args, 0)).await?) }
            })
    }
}

/// The value a call of `tool` that answered `out` resolves to: the output's
/// structured value, when the tool declares one (an output schema).
fn value_of<'a>(tool: &dyn Tool, out: &'a ToolOutput) -> Option<&'a Value> {
    out.structured
        .as_ref()
        .filter(|_| tool.output_schema().is_some())
}

fn arg(args: &[String], i: usize) -> &str {
    args.get(i).map_or("", String::as_str)
}

/// The guest side of the bridge: `tools.X()`, `describe()`, `see()`, `TOOL_NAMES`.
/// A call's answer is `j<json>` (a value) or `t<text>` ([`Bridge::call`]).
const GUEST_API: &str = r#"{
  const call = (n, a) => __call(n, JSON.stringify(a ?? {})).then(r => r[0] === 'j' ? JSON.parse(r.slice(1)) : r.slice(1));
  globalThis.tools = new Proxy({}, { get: (_, n) => typeof n === 'string' && n !== 'then' ? args => call(n, args) : undefined });
  globalThis.describe = n => __describe(JSON.stringify(n ?? null));
  globalThis.see = o => __see(JSON.stringify(o ?? {}));
  globalThis.TOOL_NAMES = Object.freeze(__names);
}"#;
