//! A job whose watchdog fails: nothing else would hold its lease or its
//! cap, so it is ended, and says why.

use crate::real::job::{PANIC_MARK, WATCHDOG_FAILED};

use super::*;

#[tokio::test]
async fn a_job_whose_watchdog_panics_is_killed_and_says_why() {
    let job = start(&format!("echo $$ > cmd; : {PANIC_MARK}; {RUNS_ON}"), HOUR).await;
    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    let late = Instant::now() + LATE;
    let state = end_by(&job, late).await;
    let runs_on = !gone_by(cmd, late).await;
    let out = detach().read(&job.files, 0, 400).await.unwrap();
    assert_eq!(
        (runs_on, state, String::from_utf8_lossy(&out).as_ref()),
        (
            false,
            DetachedState::Exited(128 + libc::SIGKILL),
            format!("haest: {WATCHDOG_FAILED}\n").as_str()
        ),
        "(the command runs on, the job stands as, its output)"
    );
}
