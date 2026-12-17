//! What std cannot do for the wrapper: its process group and its signals.

use std::{io, os::unix::process::CommandExt, process::Command};

/// The signals a job's group may get that are the command's to answer: the
/// command's own `kill 0`, a supervisor's TERM. The wrapper outlives each;
/// the command gets each at its default.
const GROUP_SIGNALS: [libc::c_int; 8] = [
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGINT,
    libc::SIGQUIT,
    libc::SIGUSR1,
    libc::SIGUSR2,
    libc::SIGPIPE,
    libc::SIGALRM,
];

/// Whether this process leads its own process group: its end kills the
/// group, which must be the job's, never its starter's.
#[expect(unsafe_code, reason = "getpgrp(2); std does not say a process's group")]
pub(super) fn leads_its_group() -> bool {
    // SAFETY: getpgrp takes no arguments, cannot fail and touches no memory.
    let group = unsafe { libc::getpgrp() };
    u32::try_from(group).is_ok_and(|g| g == std::process::id())
}

/// The wrapper ignores [`GROUP_SIGNALS`], so a signal to the job's group
/// does not end it before the job's end is written; and it takes SIGCHLD
/// at its default whatever its starter left it, since an ignored SIGCHLD
/// (handed down through exec) reaps the command before the wrapper can
/// wait for its exit status.
#[expect(unsafe_code, reason = "signal(2); std sets no signal disposition")]
pub(super) fn set_signals() {
    let ignored = GROUP_SIGNALS.map(|sig| (sig, libc::SIG_IGN));
    for (sig, disposition) in ignored.into_iter().chain([(libc::SIGCHLD, libc::SIG_DFL)]) {
        // SAFETY: SIG_IGN and SIG_DFL install no handler, so no code of
        // ours runs on the signal; `sig` is a valid, catchable signal
        // number.
        unsafe {
            libc::signal(sig, disposition);
        }
    }
}

/// `cmd`'s process gets [`GROUP_SIGNALS`] at their default, not the
/// wrapper's ignore, which exec would hand down. On Linux it is also
/// killed once the wrapper is gone (`PR_SET_PDEATHSIG`): a wrapper killed
/// for good (`kill -9`, the OOM killer) takes the command with it, rather
/// than leave it running with no lease and no cap. Only the command (the
/// job's bash): what it started does not inherit the death signal, and
/// runs on until it prints (SIGPIPE: nothing reads the pipe) or ends.
///
/// The death signal fires when the THREAD that spawned the child exits,
/// not the process: spawn `cmd` from the wrapper's main thread, which
/// lives until the job's end. macOS has nothing like it.
#[expect(
    unsafe_code,
    reason = "pre_exec: the dispositions reset between fork and exec, where only the child changes"
)]
pub(super) fn command_signals(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    let wrapper = libc::pid_t::try_from(std::process::id()).unwrap_or(libc::pid_t::MAX);
    let reset = move || {
        for sig in GROUP_SIGNALS {
            // SAFETY: signal(2) is async-signal-safe, and SIG_DFL installs
            // no handler; `sig` is a valid, catchable signal number.
            if unsafe { libc::signal(sig, libc::SIG_DFL) } == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(target_os = "linux")]
        dies_with(wrapper)?;
        Ok(())
    };
    // SAFETY: the hook runs in the forked child before exec, where only
    // async-signal-safe calls may run: it calls signal(2), prctl(2) and
    // getppid(2) alone, reads errno, the child's own, and allocates
    // nothing (an io::Error of an errno holds no allocation).
    unsafe {
        cmd.pre_exec(reset);
    }
}

/// In the forked child, before exec: SIGKILL once `wrapper`, its parent,
/// is gone. A wrapper that died between the fork and this call sends
/// nothing: the child is then not run (ESRCH).
#[cfg(target_os = "linux")]
#[expect(unsafe_code, reason = "prctl(2), getppid(2): std sets no death signal")]
fn dies_with(wrapper: libc::pid_t) -> io::Result<()> {
    let kill = libc::c_ulong::try_from(libc::SIGKILL).unwrap_or_default();
    // SAFETY: prctl(2) with PR_SET_PDEATHSIG takes the signal by value and
    // touches no memory of ours; it is async-signal-safe.
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, kill, 0, 0, 0) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: getppid(2) takes no arguments and cannot fail.
    if unsafe { libc::getppid() } != wrapper {
        return Err(io::Error::from_raw_os_error(libc::ESRCH));
    }
    Ok(())
}
