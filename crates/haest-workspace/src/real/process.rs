//! Which process a pid is: when it started, as the OS keeps it. A pid the
//! OS gave to another process since has another start, so a detached job
//! found again after a restart is signalled only while it is still the same
//! process.

use std::sync::OnceLock;

/// When process `pid` started, as text to compare (never to read): the
/// boot and the clock ticks since it on Linux, the start time to the
/// microsecond on macOS. None when there is no such process, when it ended
/// and nothing reaped it yet (a zombie: under a parent that never reaps, as
/// in a container with no init, it keeps its start for good), or on a
/// system that does not say.
pub(crate) fn started(pid: u32) -> Option<String> {
    imp::started(pid)
}

/// Whether this system says when a process started: asked once, of this
/// process (macOS and Linux with `/proc` do). Where it does not, a job
/// cannot be found again after a restart, so none is started detached.
pub(crate) fn knows_starts() -> bool {
    static KNOWS: OnceLock<bool> = OnceLock::new();
    *KNOWS.get_or_init(|| started(std::process::id()).is_some())
}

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
        if info.pbi_status == libc::SZOMB {
            return None;
        }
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
        let mut fields = rest.split_whitespace();
        // Field 3, the state: Z (zombie) and X (dead) are gone.
        if matches!(fields.next()?, "Z" | "X") {
            return None;
        }
        let ticks = fields.nth(18)?;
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
    fn a_process_that_ended_unreaped_has_none() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        // It ends, and nothing reaps it until the wait below: a zombie.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let seen = started(pid);
        child.wait().unwrap();
        assert_eq!(seen, None, "a zombie is taken for a running process");
    }

    #[test]
    fn a_process_that_is_not_there_has_none() {
        assert_eq!(started(0), None);
        // pid_max is at most 2^22 on Linux and 99_999 on macOS.
        assert_eq!(started(u32::MAX - 1), None);
    }
}
