//! A Monitor whose job runs past its timeout is killed, and its end says it
//! expired rather than how the kill made it exit; it counts as running
//! until its end is told; a kill the model asked for silences it.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::testing::task_notifications;

use super::{HANG_MS, Rig, until};
use crate::{
    inbox::Inbox,
    jobs::{
        JobHub, JobStatus, MAX_MONITOR_LINES, NewJob,
        monitor::{Monitor, end_notice, flood_notice},
    },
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
    let ended = r.hub.get(&id).unwrap();
    assert!(end.contains(&id));
    assert_eq!(ended.status, JobStatus::TimedOut);
    // The same job, its end read as if it had exited so.
    let exited = crate::Job {
        status: JobStatus::Exited,
        ..ended
    };
    assert_ne!(end, end_notice(&exited, &Monitor::default()));
    // How long it ran is its timeout, read off the job.
    let [told] = task_notifications(&end).try_into().unwrap();
    assert_eq!(told.status.as_deref(), Some("killed"));
    assert!(told.summary.ends_with("expired after 1 second"), "{end}");
}

/// What the inbox was handed, and whether the hub still had a Monitor
/// running as each arrived.
#[derive(Default)]
struct Watching {
    hub: Mutex<Option<JobHub>>,
    told: Mutex<Vec<(String, bool)>>,
}

impl Inbox for Watching {
    fn submit(&self, text: String) {
        let hub = self.hub.lock().unwrap().clone();
        let monitoring = hub.is_some_and(|h| h.awaiting());
        self.told.lock().unwrap().push((text, monitoring));
    }
}

/// T81 review V2: a host that waits while a Monitor runs (print mode)
/// waits until its end is told, not only until its process is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_runs_until_its_end_is_told() {
    let r = Rig::real();
    let inbox = Arc::new(Watching::default());
    let hub = JobHub::new(inbox.clone());
    *inbox.hub.lock().unwrap() = Some(hub.clone());
    let job = NewJob::new("echo one; printf two").with_description("w");
    let id = hub
        .monitor(job, Duration::from_secs(30), &r.ctx)
        .unwrap()
        .id;
    // An event has no status; the end has one.
    let ended = || {
        let told = inbox.told.lock().unwrap();
        told.iter()
            .any(|(t, _)| task_notifications(t).iter().any(|n| n.status.is_some()))
    };
    until(HANG_MS, ended).await;
    assert!(ended(), "never told the end of {id}");
    let told = inbox.told.lock().unwrap().clone();
    assert!(told.len() >= 2, "{told:?}");
    assert!(told.iter().all(|(_, monitoring)| *monitoring), "{told:?}");
    assert!(!hub.awaiting());
    inbox.hub.lock().unwrap().take();
}

/// T81 review V3: what a Monitor the model killed prints after the kill
/// (its pipes are drained) is told to nobody.
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_monitor_s_late_output_is_told_to_nobody() {
    let mut r = Rig::real();
    let job = NewJob::new("sleep 30");
    let id = r
        .hub
        .monitor(job, Duration::from_secs(30), &r.ctx)
        .unwrap()
        .id;
    assert!(r.hub.kill(&id));
    r.hub.shared().output(&id, "printed as it died\n");
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    assert!(
        r.notices.try_recv().is_err(),
        "a kill it asked for wakes nobody"
    );
}

/// A Monitor that prints more than its limit in a minute is stopped, and
/// says why once, last, after at most the limit's lines.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_that_floods_is_stopped_and_says_so_once() {
    let mut r = Rig::real();
    let lines = MAX_MONITOR_LINES * 20;
    let job = NewJob::new(format!("seq {lines}; sleep 30")).with_description("w");
    let id = r
        .hub
        .monitor(job, Duration::from_secs(30), &r.ctx)
        .unwrap()
        .id;
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    let ended = r.hub.get(&id).unwrap();
    assert_eq!(ended.status, JobStatus::Killed);
    let mut told = Vec::new();
    while let Ok(n) = r.notices.try_recv() {
        told.push(n);
    }
    let flood = flood_notice(&ended);
    assert_eq!(told.last(), Some(&flood), "{told:?}");
    assert_eq!(told.iter().filter(|n| **n == flood).count(), 1);
    let events = told.iter().flat_map(|n| task_notifications(n));
    let lines_told: usize = events
        .filter_map(|n| n.event)
        .map(|e| e.lines().count())
        .sum();
    assert!(lines_told <= MAX_MONITOR_LINES, "{lines_told} lines told");
}

/// A host's handler that panics as a job ends.
struct PanicsOnExit;

impl crate::jobs::JobEvents for PanicsOnExit {
    fn on_exit(&self, _: &crate::jobs::Job) {
        panic!("the host's handler panicked");
    }
}

/// T81 review V24: a Monitor whose end a host's handler panics on stops
/// counting as running all the same, so a `-p` run is not held for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_stops_counting_as_running_though_a_host_s_handler_panics() {
    let r = Rig::real();
    r.hub.set_events(PanicsOnExit);
    let job = NewJob::new("echo one").with_description("w");
    let id = r
        .hub
        .monitor(job, Duration::from_secs(30), &r.ctx)
        .unwrap()
        .id;
    until(HANG_MS, || r.hub.get(&id).unwrap().exit_code.is_some()).await;
    until(HANG_MS, || !r.hub.awaiting()).await;
    assert!(!r.hub.awaiting());
}
