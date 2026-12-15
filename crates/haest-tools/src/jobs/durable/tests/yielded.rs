//! T168: a durable run's yielded Bash call, its job started detached,
//! keeps the call's timeout as a job on pipes does.

use std::time::Duration;

use haest_core::tool::Tool;
use serde_json::json;

use super::{JobEnd, JobRecord, LEASE, Rig};
use crate::{BashOptions, BashTool, JobStatus, jobs::tests::until, testkit::input};

#[tokio::test(flavor = "multi_thread")]
async fn a_detached_yielded_call_is_killed_at_its_own_timeout_and_its_end_is_told() {
    let mut rig = Rig::new(LEASE);
    let bash = BashTool::new(
        BashOptions::default()
            .with_jobs(rig.hub.clone())
            .with_yield(Duration::from_millis(200)),
    );
    let call = json!({"command": "sleep 300", "timeout": 1500});
    let out = bash
        .execute(input(call), &rig.call("call-1"))
        .await
        .unwrap();
    assert!(
        out.content.contains("Started background job"),
        "{}",
        out.content
    );
    let id = rig.hub.running()[0].id.clone();
    // Its timeout is 1.5 s: a job still running at 10 s has none (its
    // watch renews the lease meanwhile).
    assert!(rig.hub.awaiting(), "the model awaits its end");
    let ended = || rig.hub.get(&id).is_some_and(|j| j.exit_code.is_some());
    until(10_000, ended).await;
    assert!(ended(), "the job outlived its call's timeout");
    assert_eq!(rig.hub.get(&id).unwrap().status, JobStatus::TimedOut);
    let notice = Rig::notice(&mut rig.notices).await;
    assert!(notice.contains(&id), "{notice}");
    // Its end is recorded as a timeout: a resume re-tells it as one.
    let ended = rig.job_records().into_iter().find_map(|r| match r {
        JobRecord::Ended { end } => Some(end),
        _ => None,
    });
    assert_eq!(ended, Some(JobEnd::TimedOut));
}

/// T168: a yielded call's job a later process takes on is still the
/// model's call: awaited, and killed at its timeout counted from its start.
#[tokio::test(flavor = "multi_thread")]
async fn a_yielded_calls_job_taken_on_again_keeps_its_timeout_and_is_awaited() {
    let rig = Rig::new(LEASE);
    let bash = BashTool::new(
        BashOptions::default()
            .with_jobs(rig.hub.clone())
            .with_yield(Duration::from_millis(200)),
    );
    let call = json!({"command": "sleep 300", "timeout": 3000});
    bash.execute(input(call), &rig.call("call-1"))
        .await
        .unwrap();
    // The process stops: its jobs are let go, still running.
    assert_eq!(rig.hub.release_all().len(), 1);

    let (again, mut notices) = super::hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &rig.records()).await;
    assert_eq!(adopted.running.len(), 1, "{adopted:?}");
    assert!(again.awaiting(), "the model still awaits its end");
    let id = adopted.running[0].id.clone();
    let ended = || again.get(&id).is_some_and(|j| j.exit_code.is_some());
    until(10_000, ended).await;
    assert_eq!(again.get(&id).unwrap().status, JobStatus::TimedOut);
    let notice = Rig::notice(&mut notices).await;
    assert!(notice.contains(&id), "{notice}");
}
