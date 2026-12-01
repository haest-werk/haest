//! Which process a pid is: when it started, as the OS keeps it. A pid the
//! OS gave to another process since has another start, so a detached job
//! found again after a restart is signalled only while it is still the same
//! process.

/// When process `pid` started, as text to compare (never to read): the
/// boot and the clock ticks since it on Linux, the start time to the
/// microsecond on macOS. None when there is no such process, or on a system
/// that does not say.
pub(crate) fn started(pid: u32) -> Option<String> {
    imp::started(pid)
}

/// Whether this system says when a process started: macOS and Linux. On
/// any other, a job cannot be found again after a restart, so none is
/// started detached.
pub(crate) const KNOWS_STARTS: bool = cfg!(any(target_os = "macos", target_os = "linux"));

#[cfg(target_os = "macos")]
mod imp {
    use std::mem::{MaybeUninit, size_of};

    #[expect(
        unsafe_code,
        reason = "proc_pidinfo(2) fills a C struct; std has no way to ask when a process started"
    )]
    pub(super) fn started(pid: u32) -> Option<String> {
        let pid = libc::c_int::try_from(pid).ok().filter(|p| *p > 0)?;
        let size = libc::c_int::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
        let mut info = MaybeUninit::<libc::proc_bsdinfo>::zeroed();
        // SAFETY: `info` is `size` writable bytes, and the call writes at most `size`.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        if got != size {
            return None;
        }
        // SAFETY: zeroed is a valid proc_bsdinfo (plain integers and byte
        // arrays), and the call filled it whole.
        let info = unsafe { info.assume_init() };
        Some(format!(
            "{}.{:06}",
            info.pbi_start_tvsec, info.pbi_start_tvusec
        ))
    }
}

#[cfg(target_os = "linux")]
mod imp {
    pub(super) fn started(pid: u32) -> Option<String> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The fields after the command's closing paren (a command may hold
        // spaces and parens) start at field 3; `starttime` is field 22.
        let rest = &stat[stat.rfind(')')? + 1..];
        let ticks = rest.split_whitespace().nth(19)?;
        // Ticks count from the boot: the boot's id tells two boots apart.
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
        Some(format!("{}:{ticks}", boot.trim()))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    pub(super) fn started(_pid: u32) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_a_start_and_keeps_it() {
        let me = std::process::id();
        let first = started(me).expect("this process is there");
        assert_eq!(started(me).as_deref(), Some(first.as_str()));
    }

    #[test]
    fn a_process_that_is_not_there_has_none() {
        assert_eq!(started(0), None);
        // pid_max is at most 2^22 on Linux and 99_999 on macOS.
        assert_eq!(started(u32::MAX - 1), None);
    }
}
