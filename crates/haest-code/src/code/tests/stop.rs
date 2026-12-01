//! A run stops at its deadline, and when the caller aborts.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use async_trait::async_trait;
use haest_core::{
    ToolRef, Tools,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::{arc, code_over, own_lines, probe, returned, run_in};
use crate::testkit::{MemWorkspace, Probe, ctx};

#[tokio::test]
async fn a_cpu_loop_is_stopped_at_the_deadline() {
    let started = Instant::now();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let out = run_in(
        &code_over(Tools::new(), &[]),
        "while (true) {}",
        json!({"timeout": 1000}),
        &c,
    )
    .await;
    assert!(out.is_error);
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// The caps' deadline is the default and the most: the model may ask for
/// less, never for more, and caps under a second hold too. The description
/// tells the model both, and the memory.
#[tokio::test]
async fn the_caps_deadline_is_the_default_and_the_most_the_model_may_ask_for() {
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let caps = crate::VmCaps::default()
        .with_timeout(Duration::from_secs(1))
        .with_memory_bytes(32 << 20);
    let code = code_over(Tools::new(), &[]).with_caps(caps);
    assert!(
        code.description().contains("32 MB, 1s"),
        "{}",
        code.description()
    );
    let said = code.parameters()["properties"]["timeout"]["description"].to_string();
    assert!(said.contains("default and max 1000"), "{said}");
    for asked in [json!({"timeout": 600_000}), json!({})] {
        let started = Instant::now();
        let out = run_in(&code, "while (true) {}", asked.clone(), &c).await;
        assert!(out.is_error, "{asked}");
        assert!(started.elapsed() < Duration::from_secs(5), "{asked}");
    }
    let tiny = crate::VmCaps::default().with_timeout(Duration::from_millis(300));
    let code = code_over(Tools::new(), &[]).with_caps(tiny);
    let out = run_in(&code, "while (true) {}", json!({"timeout": 50}), &c).await;
    assert!(out.is_error);
    assert_eq!(
        crate::VmCaps::default().timeout,
        Duration::from_secs(600),
        "ten minutes unless set"
    );
    let bare = code_over(Tools::new(), &[]);
    assert!(
        bare.description().contains("64 MB, 10 min"),
        "{}",
        bare.description()
    );
}

#[tokio::test]
async fn the_caller_aborting_stops_a_run_parked_on_a_slow_tool() {
    let slow = probe("mcp__s__slow", true, 10_000);
    let cancel = CancellationToken::new();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([])).with_cancel(cancel.clone());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let out = run_in(
        &code_over(vec![arc(&slow)], &[]),
        "await tools.mcp__s__slow({})",
        json!({}),
        &c,
    )
    .await;
    assert!(out.is_error);
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// A stand-in for a subagent's call: it runs beside the others though it is
/// not read-only, works until its context is cancelled, then takes a moment
/// to wind down and answers with what its work cost.
pub(super) struct Member {
    running: AtomicUsize,
    /// Whether each call's stop was final when it came
    /// ([`ToolContext::final_stop`]).
    finals: Mutex<Vec<bool>>,
}

impl Member {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            running: AtomicUsize::new(0),
            finals: Mutex::default(),
        })
    }

    /// How many calls have started.
    pub(super) fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    pub(super) fn finals(&self) -> Vec<bool> {
        self.finals.lock().unwrap().clone()
    }
}

#[async_trait]
impl Tool for Member {
    fn name(&self) -> &str {
        "mcp__s__member"
    }
    fn kind(&self) -> &str {
        "test.member"
    }
    fn description(&self) -> String {
        "A member".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn runs_together(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.running.fetch_add(1, Ordering::SeqCst);
        ctx.cancel().cancelled().await;
        let last = ctx
            .final_stop()
            .is_some_and(CancellationToken::is_cancelled);
        self.finals.lock().unwrap().push(last);
        tokio::time::sleep(Duration::from_millis(30)).await;
        let mut out = ToolOutput::error("stopped");
        out.child_cost_usd = Some(1.0);
        Ok(out)
    }
}

/// Calls that run side by side and are still running when the program is
/// cut (its deadline, the caller's stop) are stopped, and what they spent
/// until then is on the Code call: the turn's total and its cap see it.
#[tokio::test]
async fn two_side_by_side_calls_in_flight_at_the_deadline_report_their_spend() {
    let code = "await Promise.all([1, 2].map(() => tools.mcp__s__member({})))";
    let member = Member::new;
    let over = |m: &Arc<Member>| code_over(vec![ToolRef::from(m.clone())], &["mcp__s__member"]);

    let at_deadline = member();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let started = Instant::now();
    let out = run_in(&over(&at_deadline), code, json!({"timeout": 1000}), &c).await;
    assert!(out.is_error, "{}", out.content);
    assert!(started.elapsed() < Duration::from_secs(5), "cut off");
    assert_eq!(out.child_cost_usd, Some(2.0), "at the deadline");

    let stopped = member();
    let cancel = CancellationToken::new();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([])).with_cancel(cancel.clone());
    let running = stopped.clone();
    tokio::spawn(async move {
        while running.running.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    });
    let out = run_in(&over(&stopped), code, json!({}), &c).await;
    assert!(out.is_error, "{}", out.content);
    assert_eq!(out.child_cost_usd, Some(2.0), "at the caller's stop");
}

/// A program's deadline is a stop for good: a call that runs side by side
/// (a subagent's) is told so before its stop comes, and ends its work
/// instead of keeping it to go on with. The caller's stop may be a suspend:
/// it says nothing of the kind.
#[tokio::test]
async fn a_programs_deadline_is_a_final_stop_and_its_callers_stop_is_not() {
    let code = "await tools.mcp__s__member({})";
    let over = |m: &Arc<Member>| code_over(vec![ToolRef::from(m.clone())], &["mcp__s__member"]);

    let at_deadline = Member::new();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    run_in(&over(&at_deadline), code, json!({"timeout": 1000}), &c).await;
    assert_eq!(at_deadline.finals(), [true], "at the deadline");

    let stopped = Member::new();
    let cancel = CancellationToken::new();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([])).with_cancel(cancel.clone());
    let running = stopped.clone();
    tokio::spawn(async move {
        while running.running.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    });
    run_in(&over(&stopped), code, json!({}), &c).await;
    assert_eq!(stopped.finals(), [false], "at the caller's stop");
}

/// A call that never answers its stop holds the result back only for the
/// grace: the run still ends.
#[tokio::test]
async fn a_side_by_side_call_that_does_not_stop_is_dropped_after_the_grace() {
    let mut deaf = Probe::new("mcp__s__deaf", false, 60_000);
    deaf.together = true;
    let code = code_over(Tools::from_iter([ToolRef::new(deaf)]), &["mcp__s__deaf"]);
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let started = Instant::now();
    let out = run_in(
        &code,
        "await tools.mcp__s__deaf({})",
        json!({"timeout": 1000}),
        &c,
    )
    .await;
    assert!(out.is_error, "{}", out.content);
    assert!(started.elapsed() < Duration::from_secs(8), "ended");
    assert_eq!(out.child_cost_usd, None);
}

/// Says the turn time its context has left.
struct TimeLeft;

#[async_trait]
impl Tool for TimeLeft {
    fn name(&self) -> &str {
        "mcp__s__left"
    }
    fn kind(&self) -> &str {
        "test.left"
    }
    fn description(&self) -> String {
        "The turn time left".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let left = ctx.turn_time_left().map_or(-1, |d| d.as_millis() as i64);
        Ok(ToolOutput::text(left.to_string()))
    }
}

/// A call made late in a program is told the turn time left THEN, not what
/// was left when the program started: a subagent's budget is fitted to it.
#[tokio::test]
async fn a_late_call_is_told_the_turn_time_left_when_it_is_made() {
    let slow = probe("mcp__s__slow", true, 300);
    let tools = vec![arc(&slow), ToolRef::new(TimeLeft)];
    let code = "const first = Number(await tools.mcp__s__left({}))
        await tools.mcp__s__slow({})
        return [first, Number(await tools.mcp__s__left({}))]";
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]))
        .with_turn_time_left(Duration::from_secs(10));
    let out = run_in(&code_over(tools.clone(), &[]), code, json!({}), &c).await;
    let said = returned(&out).expect("two figures");
    let (first, later) = (said[0].as_i64().unwrap(), said[1].as_i64().unwrap());
    assert!(first <= 10_000 && first > 9_000, "{first}");
    assert!(later <= first - 300, "300 ms later: {first} then {later}");
    // A context with no turn time gives none.
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let out = run_in(&code_over(tools, &[]), code, json!({}), &c).await;
    assert_eq!(returned(&out), Some(json!([-1, -1])));
}

/// A call still running when the run is stopped did not fail: nothing
/// threw. The result counts it as a call, as it counts one that finished,
/// and the stop has its own line.
#[tokio::test]
async fn calls_in_flight_at_a_stop_are_counted_and_none_as_failed() {
    let code = "await Promise.all([1, 2, 3].map(() => tools.mcp__s__read({})))";
    let cancel = CancellationToken::new();
    let c = ctx(MemWorkspace::from_files::<&str, &str>([])).with_cancel(cancel.clone());
    let slow = probe("mcp__s__read", true, 10_000);
    // Stopped once all three are running.
    let running = slow.clone();
    tokio::spawn(async move {
        while running.calls() < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    });
    let started = Instant::now();
    let stopped = run_in(&code_over(vec![arc(&slow)], &[]), code, json!({}), &c).await;
    assert!(started.elapsed() < Duration::from_secs(5), "cut off");
    let quick = probe("mcp__s__read", true, 0);
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let done = run_in(&code_over(vec![arc(&quick)], &[]), code, json!({}), &c).await;
    let (stopped, done) = (own_lines(&stopped.content), own_lines(&done.content));
    assert_eq!(done.len(), 1, "the call count: {done:?}");
    assert_eq!(stopped.len(), 2, "and the stop: {stopped:?}");
    assert_eq!(stopped[0], done[0]);
}
