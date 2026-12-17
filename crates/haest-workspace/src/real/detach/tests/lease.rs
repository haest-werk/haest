//! The watchdog's lease: a job nobody renews ends itself.

use haest_core::testing::{mkfifo, waiting_at};

use super::*;

/// How many looks the lease test lets the watchdog take.
const LOOKS: usize = 5;

/// A job with a lease of two looks whose watchdog looks only when the
/// test says: its `sleep`, found first on its tools' PATH, is a stand-in
/// that waits at a gate of each look's own (`look-1`, `look-2`, ...)
/// instead of the clock. Renewed before each of three looks it runs on;
/// left alone, it ends at the second look, its last ([`LOOKS`]), and
/// takes no look after it. However late a loaded machine makes
/// either side, no look happens unasked.
#[tokio::test]
async fn a_job_whose_lease_nobody_renews_kills_itself() {
    let dir = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let gates = dir.path().to_path_buf();
    let gate = |n: usize| gates.join(format!("look-{n}"));
    for n in 1..=LOOKS {
        mkfifo(&gate(n));
    }
    // Counts its calls with builtins only, and ends 0 as `sleep` does, or
    // the watchdog's `while sleep 1` stops.
    let body = format!(
        "n=0\nread -r n < '{dir}/looks'\nn=$((n + 1))\necho \"$n\" > '{dir}/looks'\n\
         read -r _ < '{dir}/look-'\"$n\" || :\n",
        dir = gates.display(),
    );
    stand_in(tools.path(), "sleep", &body);
    let detach = RealDetach {
        tool_dirs: tools.path().display().to_string(),
        ..detach()
    };
    let files = JobFiles::new(dir.path().join("job"));
    let process = detach
        .start(RUNS_ON, dir.path(), &files, Duration::from_secs(2))
        .await
        .unwrap();
    let job = Started::new(process, files, dir);

    // Each renewal lands while the watchdog waits at the next look's gate:
    // the look before is over, the next one reads it.
    for n in 1..=3 {
        let look = waiting_at(&gate(n), LATE).await;
        detach.hold(&job.files).await.unwrap();
        drop(look);
    }
    let fourth = waiting_at(&gate(4), LATE).await;
    assert_eq!(
        detach.state(&job.process, &job.files).await,
        DetachedState::Running,
        "a renewed lease keeps it"
    );
    drop(fourth);
    drop(waiting_at(&gate(5), LATE).await);
    assert_eq!(end_of(&job).await, DetachedState::Expired);
    assert!(gone(job.process.pid as i32).await);
    let looks = std::fs::read_to_string(gates.join("looks")).unwrap();
    assert_eq!(
        looks.trim(),
        LOOKS.to_string(),
        "it ended at the second look nobody renewed, not later"
    );
}
