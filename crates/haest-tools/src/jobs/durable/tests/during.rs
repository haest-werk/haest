//! What comes while a reader looks at a durable run's job file: a cut of
//! it during a read, a cut that never ends, the job's end (T63).

use haest_core::workspace::DetachedState;

use super::{cut::read_recorded, scripted::Script};
use crate::jobs::{
    durable::{POLL, unread::CUT_WAIT},
    tests::wait_for,
};

/// The bytes a cut that came during a read moved are not the file's: the
/// resume reads the cut file from its line.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_reads_a_file_cut_during_its_read_from_its_line() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    read_recorded(&s.rig, 12).await;
    s.stop().await;
    {
        let mut file = s.job.file();
        file.print(&[b'y'; 200]);
        file.on_read = Some(Box::new(|f| {
            f.cut();
            f.print(b"after\n");
        }));
    }
    let (again, _notices, adopted) = s.resume().await;
    assert_eq!(adopted.running.len(), 1, "{adopted:?}");
    wait_for("what the job printed after the cut, in the hub", || {
        again.buffer("b1").is_some_and(|b| b.ends_with("after\n"))
    })
    .await;
    let whole = s.job.text();
    let taken = again.take("b1").unwrap();
    again.kill_all();
    assert_eq!((taken.fresh.as_str(), taken.missed), (whole.as_str(), 0));
}

/// The watch drops what it read while the file was cut under it, and reads
/// the cut file from its line.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_drops_what_it_read_while_the_file_was_cut() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    s.rig.hub.take("b1");
    {
        let mut file = s.job.file();
        file.print(&[b'y'; 200]);
        file.on_read = Some(Box::new(|f| {
            f.cut();
            f.print(b"after\n");
        }));
    }
    wait_for("what the job printed after the cut, in the hub", || {
        s.rig
            .hub
            .buffer("b1")
            .is_some_and(|b| b.ends_with("after\n"))
    })
    .await;
    let whole = s.job.text();
    let taken = s.rig.hub.take("b1").unwrap();
    assert_eq!((taken.fresh.as_str(), taken.missed), (whole.as_str(), 0));
}

/// A job whose process died mid-cut, with no word of its end, left its cut
/// under way for good: no resume waits on it. Each asks once.
#[tokio::test(start_paused = true)]
async fn a_resume_never_waits_on_a_cut_a_dead_job_left() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    read_recorded(&s.rig, 12).await;
    s.stop().await;
    {
        let mut file = s.job.file();
        file.print(&[b'y'; 200]);
        file.begin_cut();
        file.end = Some(DetachedState::Unknown);
    }
    for resume in ["first", "second"] {
        let before = s.job.file().asks_mid_cut;
        let (_again, _notices, adopted) = s.resume().await;
        assert!(adopted.running.is_empty(), "{adopted:?}");
        let asks = s.job.file().asks_mid_cut - before;
        assert_eq!(asks, 1, "the {resume} resume asked {asks} times");
    }
}

/// A running job's cut that never ends (its workspace stalled) is waited
/// out once: the look after the read does not wait again.
#[tokio::test(start_paused = true)]
async fn a_resume_waits_once_for_a_cut_that_never_ends() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    read_recorded(&s.rig, 12).await;
    s.stop().await;
    {
        let mut file = s.job.file();
        file.print(&[b'y'; 200]);
        file.begin_cut();
    }
    let (again, _notices, adopted) = s.resume().await;
    // Read before the watch it started looks.
    let asks = s.job.file().asks_mid_cut;
    again.kill_all();
    assert_eq!(adopted.running.len(), 1, "{adopted:?}");
    let one_wait = (CUT_WAIT.as_millis() / POLL.as_millis()) as usize + 1;
    assert!(
        asks <= one_wait,
        "asked {asks} times, one wait asks {one_wait}"
    );
}

/// The job printed its last line and ended while the resume read its file:
/// the resume took it as running, so the watch reads that line too.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_misses_nothing_a_job_printed_as_it_ended() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    read_recorded(&s.rig, 12).await;
    s.stop().await;
    {
        let mut file = s.job.file();
        file.print(b"middle\n");
        file.on_read = Some(Box::new(|f| {
            f.print(b"last\n");
            f.end = Some(DetachedState::Exited(0));
        }));
    }
    let (again, _notices, _adopted) = s.resume().await;
    wait_for("the job's end in the hub", || {
        again.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let taken = again.take("b1").unwrap();
    assert_eq!((taken.fresh.as_str(), taken.missed), ("middle\nlast\n", 0));
}
