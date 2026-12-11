//! A durable run's job records a newer haest wrote, with words this haest
//! does not know.

use haest_core::run::ToolRecord;
use serde_json::json;

use super::{LEASE, Rig, hub};
use crate::{
    JobStatus,
    jobs::{
        durable::JobRecord,
        tests::{HANG_MS, until},
    },
};

/// An `ended` record whose `how` a newer haest added still ends its job,
/// as `lost` (ended, how not known here): a job whose end the model took
/// in is not told again. The record was dropped whole, and the job, its
/// process gone, was told over as one that ended while nothing held it.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_ended_in_a_way_this_haest_does_not_know_is_still_ended() {
    let mut rig = Rig::new(LEASE);
    // More than a notice's tail holds, so taking the notice in is not
    // the whole read and its files stay for the adopt below.
    rig.launch(
        "head -c 5000 /dev/zero | tr '\\0' x; echo; exit 3",
        "call-1",
    )
    .await;
    let notice = Rig::notice(&mut rig.notices).await;
    rig.hub.taken_in(&notice);
    until(HANG_MS, || {
        rig.job_records()
            .iter()
            .any(|r| matches!(r, JobRecord::Told))
    })
    .await;
    let newer: Vec<ToolRecord> = (rig.records().into_iter())
        .map(|mut r| {
            if r.state["job"] == "ended" {
                r.state["end"] = json!({"how": "handed_off", "to": "host-2"});
            }
            r
        })
        .collect();
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &newer).await;
    let told = notices.try_recv().ok();
    assert!(
        told.is_none() && adopted.ended.is_empty(),
        "told again: {told:?}"
    );
    assert_eq!(again.get("b1").map(|j| j.status), Some(JobStatus::Lost));
}

/// A record of a kind a newer haest added is skipped, as another tool's
/// record is, and the job is taken on from its other records and its
/// process ([`JobRecord`] says why that is the safe side): here it ended
/// and the model never took the notice in, so it is told, once.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_record_of_a_kind_this_haest_does_not_know_is_skipped() {
    let mut rig = Rig::new(LEASE);
    rig.launch("echo result-42; exit 3", "call-1").await;
    Rig::notice(&mut rig.notices).await;
    let ended = |r: &JobRecord| matches!(r, JobRecord::Ended { .. });
    until(HANG_MS, || rig.job_records().iter().any(ended)).await;
    let mut records = rig.records();
    let first = records[0].clone();
    let moved = json!({"job": "moved", "to": "host-2"});
    records.push(ToolRecord::new(first.key, first.call_id, moved));
    let (again, mut notices) = hub(&rig.jobs_dir, LEASE);
    let adopted = rig.adopt(&again, &records).await;
    assert_eq!(adopted.told_again.len(), 1, "{adopted:?}");
    Rig::notice(&mut notices).await;
    assert!(notices.try_recv().is_err(), "told once");
}
