//! The Monitor tool over real processes: its lines arrive as they are
//! printed, its end after them, and a kill the model asked for says
//! nothing. Its timeout, its flood stop and its races: `jobs/tests/monitor.rs`.

use std::time::Duration;

use haest_core::{testing::task_notifications, tool::Tool};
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

/// Start a Monitor of `command`, `timeout` ms long; its job id.
async fn monitor(r: &Rig, command: &str, timeout: u64) -> String {
    let tool = MonitorTool::new(r.hub.clone());
    let v = json!({"command": command, "description": "test monitor", "timeout_ms": timeout});
    let out = tool.execute(input(v), &r.ctx).await.unwrap();
    assert!(!out.is_error, "{}", out.content);
    let id = r.hub.running()[0].id.clone();
    assert!(out.content.contains(&id));
    id
}

/// Every notice until one says `id` ended (or HANG_MS pass): its block has
/// a status, which an event's has not.
async fn notices_to_end(notices: &mut UnboundedReceiver<String>, id: &str) -> Vec<String> {
    let mut all = Vec::new();
    let wait = Duration::from_millis(HANG_MS);
    while let Ok(Some(n)) = tokio::time::timeout(wait, notices.recv()).await {
        let ended = (task_notifications(&n).iter()).any(|b| b.task_id == id && b.status.is_some());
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
    let id = monitor(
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
async fn a_monitor_the_model_kills_says_nothing_more() {
    let mut r = Rig::real();
    let id = monitor(&r, "sleep 30", 30_000).await;
    assert!(r.hub.kill(&id));
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    assert!(
        r.notices.try_recv().is_err(),
        "a kill it asked for wakes nobody"
    );
}

/// T168 review R2: a Monitor's description and start message name TaskStop
/// only where the agents can call it (`JobHub::set_task_stop_offered`): a model
/// sent to a tool it does not have gives up.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_names_task_stop_only_where_it_is_offered() {
    for offered in [false, true] {
        let r = Rig::real();
        r.hub.set_task_stop_offered(offered);
        let tool = MonitorTool::new(r.hub.clone());
        let v = json!({"command": "sleep 30", "description": "w"});
        let out = tool.execute(input(v), &r.ctx).await.unwrap().content;
        assert_eq!(out.contains("TaskStop"), offered, "{out}");
        let about = tool.description();
        assert_eq!(about.contains("TaskStop"), offered, "{about}");
        r.hub.kill_all();
    }
}

/// T81 review V4: a subagent that starts a Monitor is told it hears of it
/// only while its turn runs; main is told no such thing.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_is_told_its_monitor_tells_it_only_while_it_runs() {
    let r = Rig::real();
    let tool = MonitorTool::new(r.hub.clone());
    let mut said = Vec::new();
    for ctx in [r.ctx.clone(), r.ctx.clone().with_subagent("haest-helper-1")] {
        let v = json!({"command": "sleep 30", "description": "w"});
        let out = tool.execute(input(v), &ctx).await.unwrap().content;
        let id = r.hub.running().last().unwrap().id.clone();
        said.push(out.replace(&id, "ID"));
        r.hub.kill(&id);
    }
    assert_ne!(said[0], said[1]);
}
