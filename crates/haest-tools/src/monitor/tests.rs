//! A watch over real processes: its lines arrive as they are printed, its
//! end after them; it is stopped for flooding, and a kill the model asked
//! for says nothing. Its timeout: `jobs/tests/monitor.rs`.

use std::time::Duration;

use haest_core::tool::Tool;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

use super::MonitorTool;
use crate::{
    jobs::{
        JobStatus,
        tests::{HANG_MS, Rig, until},
    },
    testkit::input,
};

/// Start a watch of `command`, `timeout` ms long; its job id.
async fn watch(r: &Rig, command: &str, timeout: u64) -> String {
    let monitor = MonitorTool::new(r.hub.clone());
    let v = json!({"command": command, "description": "test watch", "timeout": timeout});
    let out = monitor.execute(input(v), &r.ctx).await.unwrap();
    assert!(!out.is_error, "{}", out.content);
    let id = r.hub.running()[0].id.clone();
    assert!(out.content.contains(&id));
    id
}

/// Every notice until one names `id` as ended (or HANG_MS pass).
async fn notices_to_end(notices: &mut UnboundedReceiver<String>, id: &str) -> Vec<String> {
    let mut all = Vec::new();
    let wait = Duration::from_millis(HANG_MS);
    while let Ok(Some(n)) = tokio::time::timeout(wait, notices.recv()).await {
        let ended = n.lines().count() == 1 && n.contains(id);
        all.push(n);
        if ended {
            break;
        }
    }
    all
}

#[tokio::test(flavor = "multi_thread")]
async fn each_line_arrives_as_it_is_printed_and_the_end_comes_last() {
    let mut r = Rig::real();
    let id = watch(
        &r,
        "echo one; sleep 0.3; echo two; sleep 0.3; printf three",
        30_000,
    )
    .await;
    let first = tokio::time::timeout(Duration::from_millis(HANG_MS), r.notices.recv())
        .await
        .unwrap()
        .unwrap();
    // Told while the job still runs, before the rest is printed.
    assert!(first.contains("one") && !first.contains("two"), "{first}");
    assert!(r.hub.get(&id).unwrap().status == JobStatus::Running);
    let rest = notices_to_end(&mut r.notices, &id).await;
    let (end, events) = rest.split_last().unwrap();
    let told = events.join("\n");
    // A last line with no newline is told at the end, before the end.
    assert!(told.contains("two") && told.contains("three"), "{told}");
    assert!(end.contains(&id) && !end.contains("three"), "{end}");
    assert_eq!(r.hub.get(&id).unwrap().exit_code, Some(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_that_floods_is_stopped_and_says_so_once() {
    let mut r = Rig::real();
    let lines = super::MAX_MONITOR_LINES * 20;
    let id = watch(&r, &format!("seq {lines}; sleep 30"), 30_000).await;
    until(HANG_MS, || {
        r.hub.get(&id).unwrap().status != JobStatus::Running
    })
    .await;
    assert_eq!(r.hub.get(&id).unwrap().status, JobStatus::Killed);
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    let mut told = Vec::new();
    while let Ok(n) = r.notices.try_recv() {
        told.push(n);
    }
    let lines_told: usize = told.iter().map(|n| n.lines().count() - 1).sum();
    assert!(
        lines_told <= super::MAX_MONITOR_LINES,
        "{lines_told} lines told"
    );
    // The last says why it stopped; nothing follows the kill.
    assert!(told.last().unwrap().contains(&id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watch_the_model_kills_says_nothing_more() {
    let mut r = Rig::real();
    let id = watch(&r, "sleep 30", 30_000).await;
    assert!(r.hub.kill(&id));
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    assert!(
        r.notices.try_recv().is_err(),
        "a kill it asked for wakes nobody"
    );
}
