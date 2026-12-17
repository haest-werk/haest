//! The watchdog's lease: a job nobody renews ends itself. Which look ends
//! it is the watchdog's own tests' (`job::watchdog::tests`); here, a real
//! job.

use super::*;

#[tokio::test]
async fn a_job_whose_lease_nobody_renews_kills_itself() {
    let job = start(&format!("echo $$ > cmd; {RUNS_ON}"), Duration::from_secs(1)).await;
    // Held until the command runs: a loaded machine that starts it late
    // does not see its lease end first.
    let held = Held::of(&job);
    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    drop(held);
    let late = Instant::now() + LATE;
    let state = end_by(&job, late).await;
    let runs_on = !gone_by(cmd, late).await;
    assert_eq!(
        (runs_on, state),
        (false, DetachedState::Expired),
        "after its lease: (the command runs on, the job stands as)"
    );
    assert!(gone(job.process.pid as i32).await, "the wrapper runs on");
}

/// Renewed past its lease's time, then let go: it runs while it is held,
/// and ends once it is not. Held until the command has seen five seconds
/// pass, past its lease of two (three looks): a hold that did nothing
/// would have let it end.
#[tokio::test]
async fn a_renewed_lease_keeps_its_job() {
    let job = start(
        &format!("echo $$ > cmd; sleep 5; echo held > held; {RUNS_ON}"),
        Duration::from_secs(2),
    )
    .await;
    let held = Held::of(&job);
    let cwd = job.files.dir().parent().unwrap().to_path_buf();
    let cmd = pid_in(&cwd, "cmd").await;
    let deadline = Instant::now() + LATE;
    while !cwd.join("held").exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let state = detach().state(&job.process, &job.files).await;
    drop(held);
    assert_eq!(state, DetachedState::Running, "held, it ended");
    assert_eq!(end_of(&job).await, DetachedState::Expired);
    assert!(gone(cmd).await);
}
