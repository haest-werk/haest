//! Control dirs, where sessions put their sockets, and the tether that
//! ends every background session in this process's control dirs once this
//! process is gone, however it ended.
//!
//! A background session runs in a session of its own and ends only when
//! asked (`close`, SIGTERM, SIGINT). [`Background`](super::background::Background)
//! asks when it drops, but a test binary ended by a signal (a runner's
//! timeout sends SIGTERM to its whole process group, Ctrl+C sends SIGINT)
//! runs no drop: its sessions ran on for days. The tether does not
//! need one. It is a guard: it ends what a dead test left, since nothing
//! in a test process can make a signal that ends it run its drops.

use std::{
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{ChildStdin, Command, Stdio},
    sync::LazyLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Where every control dir of this process starts.
const ROOT: &str = "/tmp/hc-";

/// What ends every control dir's name in this process: its pid, and a mark
/// of when it ran, so a dir of an earlier process that had this pid is not
/// this one's, nor are the sessions in it.
static RUN: LazyLock<String> = LazyLock::new(|| {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("{}x{:04x}", std::process::id(), nanos & 0xffff)
});

/// The tether: `$1` is [`ROOT`], `$2` [`RUN`]. Its stdin is a pipe only
/// this process writes to, so `read` returns once this process is gone.
/// Then every process on one of this process's control dirs (a background
/// session, the `--bg` that may still be starting one, an `attach`) gets
/// SIGTERM, which a session ends at as `stop` does, and SIGCONT, for one a
/// `kill_tree` stopped part way: each once, as it is found, looking again
/// every 0.1 s until two looks in a row find none, so a session a starter
/// brings up meanwhile is found too (and a starter forked but not yet
/// `exec`ed at one look, its argv still the test's, at the next). What
/// still runs 10 s later, looked up again, gets SIGKILL. Last, this run's
/// control dirs go (`$1*-$2`: the mark makes them this process's alone).
/// The pattern is assembled here, never written out in the script, so
/// `pgrep -f` does not find the tether itself.
const TETHER: &str = r#"read -r _
ours="--control-dir=$1[^ ]*-$2( |\$)"
sent=" "
empty=0
end=$(($(date +%s) + 10))
while [ "$empty" -lt 2 ] && [ "$(date +%s)" -lt "$end" ]; do
  if pids=$(pgrep -f -- "$ours"); then
    empty=0
    for pid in $pids; do
      case $sent in *" $pid "*) continue ;; esac
      kill -TERM "$pid"
      kill -CONT "$pid"
      sent="$sent$pid "
    done 2>/dev/null
  else
    empty=$((empty + 1))
  fi
  sleep 0.1
done
pids=$(pgrep -f -- "$ours") && kill -KILL $pids
rm -rf "$1"*"-$2"
"#;

/// The tether's end of the pipe, open for as long as this process lives:
/// started with the first control dir, before any session can use one.
/// None where it could not start (no `sh`): sessions then end only by
/// their drops. macOS marks a new pipe close-on-exec a step after making
/// it, so a child another test spawns in that moment may hold this end
/// too: the tether then waits for that child as well.
static TETHERED: LazyLock<Option<ChildStdin>> = LazyLock::new(|| {
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", TETHER, "tether", ROOT, RUN.as_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Out of this process's group: a runner's signal to the group
        // ends this process, not its tether.
        .process_group(0);
    // Never waited for: it ends only after this process has.
    sh.spawn().ok()?.stdin.take()
});

/// A control dir short enough for a socket path (a temp dir's own path can
/// be most of the 104 bytes one may have); gone at the end. Every
/// background session started in it ends with this process at the latest
/// (the tether).
pub(crate) struct ControlDir(pub PathBuf);

impl ControlDir {
    pub(crate) fn new(name: &str) -> Self {
        LazyLock::force(&TETHERED);
        let dir = PathBuf::from(format!("{ROOT}{name}-{}", *RUN));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    pub(crate) fn flag(&self) -> String {
        format!("--control-dir={}", self.0.display())
    }

    /// The one session's id, once its discovery file is there.
    pub(crate) fn sid(&self) -> String {
        for _ in 0..500 {
            let found = std::fs::read_dir(&self.0).ok().and_then(|entries| {
                entries
                    .filter_map(|e| e.ok()?.path().file_name()?.to_str().map(String::from))
                    .find_map(|n| n.strip_suffix(".json").map(String::from))
            });
            if let Some(sid) = found {
                return sid;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no discovery file in {}", self.0.display());
    }

    pub(crate) fn is_empty(&self) -> bool {
        std::fs::read_dir(&self.0).map_or(true, |mut d| d.next().is_none())
    }
}

impl Drop for ControlDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
