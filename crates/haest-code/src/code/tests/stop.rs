//! A run stops at its deadline, and when the caller aborts.

use std::time::{Duration, Instant};

use haest_core::{Tools, tool::Tool};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{arc, code_over, own_lines, probe, run_in};
use crate::testkit::{MemWorkspace, ctx};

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
