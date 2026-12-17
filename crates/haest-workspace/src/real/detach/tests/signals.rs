//! The signals' dispositions: what the wrapper's starter hands down
//! through exec, and what the wrapper hands its command.

use std::ffi::OsString;

use super::*;

/// A starter that ignores SIGCHLD hands that down through exec. On Linux
/// an ignored SIGCHLD has the kernel reap the command itself, and the
/// wrapper's wait finds no child. The wrapper takes SIGCHLD back at its
/// default, so the job still ends with its command's code. macOS reaps
/// only for a process that ignored SIGCHLD itself, not for one handed the
/// ignore through exec, so there this passes with or without the default.
/// The starter is bash: dash (Debian's `sh`) hands down no ignored
/// SIGCHLD.
#[tokio::test]
async fn a_wrapper_handed_an_ignored_sigchld_still_gets_its_commands_code() {
    let own = crate::testing::own::wrapper();
    let bash = exec::which("bash", Path::new("/"), &env()).unwrap();
    let ignoring = JobWrapper::new(bash).with_args(
        ["-c", "trap '' CHLD; exec \"$@\"", "bash"]
            .map(OsString::from)
            .into_iter()
            .chain([own.program.into_os_string()])
            .chain(own.args),
    );
    let d = RealDetach {
        wrapper: ignoring,
        ..detach()
    };
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let process = d
        .start("echo hi; exit 3", dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started::new(process, files, dir);
    assert_eq!(end_of(&job).await, DetachedState::Exited(3));
    assert_eq!(d.read(&job.files, 0, 64).await.unwrap(), b"hi\n");
}

/// The wrapper ignores the group's signals to outlive them; its command
/// gets them at their default, as if the wrapper were not there. A bash
/// that starts with a signal ignored cannot take it back: here its USR1
/// to itself would be nothing, and the command would exit 0.
#[tokio::test]
async fn the_command_gets_the_groups_signals_at_their_default() {
    let job = start("kill -USR1 $$; exit 0", HOUR).await;
    assert_eq!(
        end_of(&job).await,
        DetachedState::Exited(128 + libc::SIGUSR1)
    );
}

/// Linux: a wrapper killed for good (`kill -9`, the OOM killer) takes its
/// command with it (`PR_SET_PDEATHSIG`), which would run on with no lease
/// and no cap. Only the wrapper is killed here, not its group.
#[cfg(target_os = "linux")]
#[tokio::test]
#[expect(
    unsafe_code,
    reason = "kill(2) of the wrapper alone; std kills only a Child"
)]
async fn a_wrapper_killed_for_good_takes_its_command_with_it() {
    let job = start(&format!("echo $$ > cmd; {RUNS_ON}"), HOUR).await;
    let cmd = pid_in(job.files.dir().parent().unwrap(), "cmd").await;
    let wrapper = libc::pid_t::try_from(job.process.pid).unwrap();
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    assert_eq!(unsafe { libc::kill(wrapper, libc::SIGKILL) }, 0);
    assert!(gone(cmd).await, "the command runs on without its wrapper");
}
