//! A Monitor whose job runs past its timeout is killed, and its end says it
//! expired rather than how the kill made it exit.

use std::time::Duration;

use super::{HANG_MS, Rig, until};
use crate::jobs::{
    NewJob,
    monitor::{Monitor, end_notice},
};

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_runs_past_its_timeout_is_killed_and_its_end_says_it_expired() {
    let mut r = Rig::real();
    let timeout = Duration::from_secs(1);
    let job = NewJob::new("while true; do sleep 1; done");
    let id = r.hub.monitor(job, timeout, &r.ctx).unwrap().id;
    let wait = Duration::from_millis(HANG_MS);
    let end = tokio::time::timeout(wait, r.notices.recv())
        .await
        .unwrap()
        .unwrap();
    until(HANG_MS, || r.hub.running().is_empty()).await;
    assert!(r.hub.running().is_empty(), "killed at its timeout");
    // The same job, its end read as if it had exited so.
    let ended = r.hub.get(&id).unwrap();
    assert!(end.contains(&id));
    assert_ne!(end, end_notice(&ended, &Monitor::new(timeout)));
}
