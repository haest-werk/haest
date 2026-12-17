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
#[tokio::test]
async fn a_wrapper_handed_an_ignored_sigchld_still_gets_its_commands_code() {
    let own = crate::testing::own::wrapper();
    let ignoring = JobWrapper::new("/bin/sh").with_args(
        ["-c", "trap '' CHLD; exec \"$@\"", "sh"]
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
