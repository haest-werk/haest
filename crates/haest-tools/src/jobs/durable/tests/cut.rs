//! A durable run's job whose output file the workspace cut back past its
//! cap while a reader's offset pointed into the file before the cut: the
//! resume, the watch, and the end that keeps an ended job's file each read
//! the cut file from its start, however far it has grown since (T63).

use std::time::Duration;

use haest_core::workspace::DetachedState;
use serde_json::json;

use super::{Gates, JobRecord, Rig, hub, scripted::Script};
use crate::jobs::{MAX_BUFFER, durable::unread::KEPT, tests::wait_for};

/// The model reads what the hub holds of b1, `upto` bytes into its file,
/// and that read is in the records.
pub(super) async fn read_recorded(rig: &Rig, upto: u64) {
    rig.hub.take("b1");
    let read = |r: &JobRecord| matches!(r, JobRecord::Read { upto: u, .. } if *u == upto);
    wait_for("the model's read in the records", || {
        rig.job_records().iter().any(read)
    })
    .await;
}

/// How many bytes the line at the start of a kept file says went.
fn said_gone(kept: &str) -> Option<usize> {
    let head = kept.lines().next()?;
    head.split_whitespace()
        .find_map(|w| w.trim_start_matches('(').parse().ok())
}

/// The model read `first` bytes of a real job's output, and haest stopped;
/// the job printed past its cap, the watchdog cut its file, and the job
/// printed `after` bytes more. The resume hands the model the whole cut
/// file, its line first, and misses nothing.
async fn resumed_after_a_real_cut(first: usize, after: usize) {
    let rig = Rig::new(Duration::from_secs(30));
    let gates = Gates::new(&rig.dir, &["go1", "go2", "hold"]);
    // `head -c 0` is an error on macOS: nothing after the cut prints nothing.
    let then = match after {
        0 => String::new(),
        n => format!("head -c {n} /dev/zero | tr '\\0' b; "),
    };
    // Past the 64 MiB cap by 91 KB: what a cut part way through it leaves
    // after its line stays well under what the hub's buffer holds.
    rig.launch(
        &format!(
            "head -c {first} /dev/zero | tr '\\0' a; read -r _ < go1; \
             head -c 67200000 /dev/zero; read -r _ < go2; {then}read -r _ < hold"
        ),
        "call-1",
    )
    .await;
    wait_for("the job's first output in the hub", || {
        rig.hub.buffer("b1").is_some_and(|b| b.len() == first)
    })
    .await;
    read_recorded(&rig, first as u64).await;
    rig.hub.release_all();
    gates.open("go1").await;
    let output = rig.first_job().0.files.output();
    let size = || std::fs::metadata(&output).map_or(u64::MAX, |m| m.len());
    let cut = || {
        size() < 60_000_000
            && std::fs::read_to_string(&output).is_ok_and(|s| s.starts_with("[haest:"))
    };
    wait_for("the watchdog's cut", cut).await;
    gates.open("go2").await;
    let tail = "b".repeat(after);
    let printed = || std::fs::read_to_string(&output).is_ok_and(|s| s.ends_with(&tail));
    wait_for("what the job printed after the cut", printed).await;
    let whole = std::fs::read_to_string(&output).unwrap();

    let (again, _notices) = hub(&rig.jobs_dir, Duration::from_secs(30));
    let adopted = rig.adopt(&again, &rig.records()).await;
    let taken = again.take("b1").map(|t| (t.fresh, t.missed));
    again.kill_all();
    assert_eq!(adopted.running.len(), 1, "{adopted:?}");
    assert_eq!(
        taken,
        Some((whole, 0)),
        "the model read {first} bytes before the cut"
    );
}

/// The card's W2 case: the model read less than the cut's line holds, and
/// the job printed nothing after the cut. The file never got shorter than
/// the model's read, so only the count of cuts shows the cut.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_reads_a_file_cut_after_a_short_read_from_its_line() {
    resumed_after_a_real_cut(12, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_reads_a_file_cut_and_regrown_past_the_models_read_from_its_line() {
    resumed_after_a_real_cut(50, 300).await;
}

/// The watch read 50 bytes; the file was cut, and 300 bytes followed the
/// cut, before it looked again: it reads the cut file from its start.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_reads_a_file_cut_and_regrown_past_its_offset_from_its_line() {
    let s = Script::launch().await;
    s.job.file().print(&[b'a'; 50]);
    s.heard(50).await;
    s.rig.hub.take("b1");
    {
        let mut file = s.job.file();
        file.cut();
        file.print(&[b'b'; 300]);
    }
    let whole = s.job.text();
    wait_for("what the job printed after the cut, in the hub", || {
        s.rig
            .hub
            .buffer("b1")
            .is_some_and(|b| b.ends_with(&"b".repeat(300)))
    })
    .await;
    let taken = s.rig.hub.take("b1").unwrap();
    assert_eq!((taken.fresh.as_str(), taken.missed), (whole.as_str(), 0));
}

/// A watch never reads the file while a cut is under way: the cut's line
/// is over the old file's start, and the file is not cut down to it yet.
/// Read then from an offset inside the line, it gives the line's middle,
/// then old output, as what the job printed.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_never_reads_a_file_while_its_cut_is_under_way() {
    let s = Script::launch().await;
    s.job.file().print(b"starting...\n");
    s.heard(12).await;
    s.rig.hub.take("b1");
    {
        let mut file = s.job.file();
        file.print(&[b'y'; 200]);
        file.begin_cut();
    }
    // Asked twice: the watch's first look is over, and it read nothing.
    wait_for("the watch's looks at the file mid-cut", || {
        s.job.file().asks_mid_cut >= 2
    })
    .await;
    {
        let mut file = s.job.file();
        file.end_cut();
        file.print(b"after\n");
    }
    let whole = s.job.text();
    wait_for("what the job printed after the cut, in the hub", || {
        s.rig
            .hub
            .buffer("b1")
            .is_some_and(|b| b.ends_with("after\n"))
    })
    .await;
    let taken = s.rig.hub.take("b1").unwrap();
    assert_eq!((taken.fresh.as_str(), taken.missed), (whole.as_str(), 0));
}

/// The model read 900,000 bytes; the file was cut, 1,500,000 bytes
/// followed, and the job ended, all before the watch looked again. The
/// line of the file kept for a later process counts what went from the cut
/// file's start: the model has read none of that file.
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_jobs_kept_file_counts_what_went_from_the_cut_files_start() {
    let s = Script::launch().await;
    s.job.file().print(&vec![b'a'; 900_000]);
    s.heard(900_000).await;
    s.rig.hub.take("b1");
    let size = {
        let mut file = s.job.file();
        file.cut();
        file.print(&vec![b'b'; 1_500_000]);
        file.end = Some(DetachedState::Exited(0));
        file.bytes.len()
    };
    wait_for("the job's end in the hub", || {
        s.rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let kept = s.job.text();
    let rest = kept
        .split_once('\n')
        .map_or(kept.as_str(), |(_, rest)| rest);
    let kept_size = KEPT as usize;
    assert_eq!(
        said_gone(&kept),
        Some(size - kept_size),
        "{:?}",
        kept.lines().next()
    );
    assert_eq!(rest.len(), kept_size, "the kept file's end");
}

/// The model read 900,000 bytes, and haest stopped; the file was cut,
/// 1,500,000 bytes followed, and the job ended. The resume hands the model
/// the end of the cut file and counts what it missed from that file's
/// start, and so does the line of the file it keeps.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_counts_what_the_model_missed_from_the_cut_files_start() {
    let s = Script::launch().await;
    s.job.file().print(&vec![b'a'; 900_000]);
    s.heard(900_000).await;
    read_recorded(&s.rig, 900_000).await;
    s.stop().await;
    let size = {
        let mut file = s.job.file();
        file.cut();
        file.print(&vec![b'b'; 1_500_000]);
        file.end = Some(DetachedState::Exited(0));
        file.bytes.len()
    };
    let (again, _notices, adopted) = s.resume().await;
    assert_eq!(adopted.ended.len(), 1, "{adopted:?}");
    let kept = s.job.text();
    let taken = again.take("b1").unwrap();
    assert_eq!(
        (taken.fresh.len(), taken.missed),
        (MAX_BUFFER, size - MAX_BUFFER)
    );
    assert_eq!(said_gone(&kept), Some(size - KEPT as usize));
}

/// The workspace cut the file, and the model read the cut file (95 bytes);
/// the job printed past what a kept file holds and ended, and keeping its
/// file failed. The read that stands is of the cut file, so the resume
/// hands the model what followed its read, none of what it read.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_after_a_failed_keep_reads_on_from_the_models_read() {
    let s = Script::launch().await;
    {
        let mut file = s.job.file();
        file.cut();
        file.print(b"read\n");
    }
    s.heard(95).await;
    read_recorded(&s.rig, 95).await;
    // 10 bytes past what the hub's buffer holds: from its end, the buffer
    // reaches back into what the model read.
    let rest = "c".repeat(MAX_BUFFER + 10 - 95);
    {
        let mut file = s.job.file();
        file.print(rest.as_bytes());
        file.cut_fails = true;
        file.end = Some(DetachedState::Exited(0));
    }
    wait_for("the job's end in the hub", || {
        s.rig.hub.get("b1").is_some_and(|j| j.exit_code.is_some())
    })
    .await;
    let (again, _notices, adopted) = s.resume().await;
    assert_eq!(adopted.told_again.len(), 1, "{adopted:?}");
    let taken = again.take("b1").unwrap();
    assert!(
        taken.fresh == rest && taken.missed == 0,
        "the model was handed {} bytes, {} missed, from {:?}",
        taken.fresh.len(),
        taken.missed,
        &taken.fresh[..20]
    );
}

/// A resume never reads the file while a cut is under way: it waits the
/// cut out, then reads the cut file from its start.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_waits_out_a_cut_under_way() {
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
    let job = s.job.clone();
    let resume = tokio::spawn(async move {
        let resumed = s.resume().await;
        (s, resumed)
    });
    wait_for("the resume's look at the file mid-cut", || {
        job.file().asks_mid_cut >= 1
    })
    .await;
    {
        let mut file = job.file();
        file.end_cut();
        file.print(b"after\n");
    }
    let whole = job.text();
    let (s, (again, _notices, adopted)) = resume.await.unwrap();
    assert_eq!(adopted.running.len(), 1, "{adopted:?}");
    wait_for("what the job printed after the cut, in the hub", || {
        again.buffer("b1").is_some_and(|b| b.ends_with("after\n"))
    })
    .await;
    let taken = again.take("b1").unwrap();
    again.kill_all();
    drop(s);
    assert_eq!((taken.fresh.as_str(), taken.missed), (whole.as_str(), 0));
}

/// A read an older haest recorded has no count of cuts: it reads as 0, so
/// a session it wrote still resumes where the model read to.
#[test]
fn an_older_haests_read_has_no_count_of_cuts() {
    let older = json!({"job": "read", "upto": 12});
    let read = serde_json::from_value(older).unwrap();
    assert!(
        matches!(read, JobRecord::Read { upto: 12, cuts: 0 }),
        "{read:?}"
    );
}
