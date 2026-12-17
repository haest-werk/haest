//! F1: a job whose processes cannot fork. The bash wrapper's watchdog
//! forked at every look (`sleep`, `wc`, `$(...)`); when no process could
//! be had, bash retried for about 15 seconds, then gave up and exited, and
//! the job ran on with no lease and no cap. The job wrapper starts no
//! process once its command runs, so both still hold.
//!
//! A full process table would starve every other process too. This
//! squeezes only the job: in a copy of this test binary the job is started
//! under a process limit (RLIMIT_NPROC) a little over what the user runs,
//! then a filler of its own, under a limit a little over the job's, starts
//! processes that hold the user's count past both and keeps it there. The
//! job, and nothing else, cannot fork, for as long as the test holds it;
//! the test checks it, with a fork of its own under the job's limit.
//! Every process the test starts is in a group it kills as it ends; the
//! filler's holders end in a minute by themselves too.
//!
//! The limit counts the user's processes (on Linux their threads), which a
//! root process is not held to: as root the test passes for nothing.

use std::{
    io::{BufRead, BufReader},
    os::unix::{fs::MetadataExt, process::CommandExt},
    process::Command,
};

use haest_core::testing::{in_a_copy, mkfifo, waiting_at};

use super::*;

/// The job's room over the user's count at its start: its wrapper, its
/// threads and its command, with other processes starting meanwhile.
const SLACK: u64 = 64;

/// How far over the job's limit the filler holds the user's count: the
/// processes that end between two of the filler's tries.
const MARGIN: u64 = 32;

/// The job's output cap: its command prints four times that.
const CAP: u64 = 10_000;

/// How long a step under the squeeze may take: the watchdog looks once a
/// second.
const SQUEEZED_LATE: Duration = Duration::from_secs(10);

/// Set in the filler's copy of this test binary.
const FILL: &str = "HAEST_TEST_SQUEEZE_FILL";

/// What the filler prints once the user's count is full.
const FULL: &str = "FULL";

#[test]
fn a_job_that_cannot_fork_still_ends_with_its_lease_and_keeps_its_cap() {
    if !in_a_copy(
        "real::detach::tests::squeeze::a_job_that_cannot_fork_still_ends_with_its_lease_and_keeps_its_cap",
    ) {
        return;
    }
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(squeezed_job());
}

async fn squeezed_job() {
    let dir = tempfile::tempdir().unwrap();
    let uid = std::fs::metadata(dir.path()).unwrap().uid();
    if uid == 0 {
        return; // Root is not held to the limit.
    }
    for gate in ["go", "hold"] {
        mkfifo(&dir.path().join(gate));
    }
    // Builtins only once it runs: it never forks.
    let command = format!(
        "echo $$ > cmd; read -r _ < go; \
         for i in {{1..{lines}}}; do printf '%099d\\n' 0; done; read -r _ < hold",
        lines = 4 * CAP / 100,
    );
    let small = RealDetach {
        cap: CAP,
        ..detach()
    };
    let files = JobFiles::new(dir.path().join("job"));
    let limit = users_processes(uid) + SLACK;
    let process = {
        let _limit = Limit::to(limit);
        small
            .start(&command, dir.path(), &files, Duration::from_secs(2))
            .await
            .unwrap()
    };
    let job = Started::new(process, files, dir);
    let held = Held::of(&job);
    let cwd = job.files.dir().parent().unwrap().to_path_buf();
    pid_in(&cwd, "cmd").await;

    let filler = Filler::start(limit + MARGIN);
    let squeezed = cannot_fork_under(limit);
    // Two looks under the squeeze at least: the one that cuts, then the
    // one that ends the job. A watchdog that forks retries its fork for
    // seconds at each (bash: about 15, then it gives up and exits), past
    // each wait here.
    drop(waiting_at(&cwd.join("go"), LATE).await);
    let cut = settled_cut(&small, &job).await;
    drop(held);
    let state = end_by(&job, Instant::now() + SQUEEZED_LATE).await;
    let group_gone = !job.group.runs();
    drop(filler);
    assert_eq!(
        (squeezed, cut, state, group_gone),
        (true, true, DetachedState::Expired, true),
        "(nothing could fork under the job's limit, the cap held, the job ended as, its group is gone)"
    );
}

/// Whether a process under the process limit `limit` cannot fork: the
/// squeeze holds. A process that may run past its limit (root, Linux's
/// CAP_SYS_RESOURCE or CAP_SYS_ADMIN) forks, and the test fails rather
/// than pass for nothing.
fn cannot_fork_under(limit: u64) -> bool {
    let _limit = Limit::to(limit);
    match Command::new("true").stdin(Stdio::null()).spawn() {
        Ok(mut forked) => {
            let _ = forked.wait();
            false
        }
        Err(e) => e.raw_os_error() == Some(libc::EAGAIN),
    }
}

/// Whether the job's output was cut back under its cap within
/// [`SQUEEZED_LATE`], the cut counted done.
async fn settled_cut(detach: &RealDetach, job: &Started) -> bool {
    let deadline = Instant::now() + SQUEEZED_LATE;
    while Instant::now() < deadline {
        let size = detach.size(&job.files).await.unwrap();
        let cut = matches!(detach.cuts(&job.files).await.unwrap(), Cuts::Settled(n) if n > 0);
        if cut && size <= CAP {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// How many processes (on Linux, threads) the user `uid` runs: what the
/// process limit counts.
fn users_processes(uid: u32) -> u64 {
    let mut ps = Command::new("ps");
    ps.args(["-U", &uid.to_string()]);
    if cfg!(target_os = "linux") {
        ps.args(["-L", "-o", "lwp="]);
    } else {
        ps.args(["-o", "pid="]);
    }
    let out = ps.output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().count() as u64
}

/// This process's process limit, lowered while it lives (its children
/// started meanwhile keep the lower one), put back once it drops.
struct Limit(libc::rlimit);

impl Limit {
    #[expect(
        unsafe_code,
        reason = "getrlimit/setrlimit(2): std sets no process limit"
    )]
    fn to(soft: u64) -> Self {
        let mut old = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `old` is a valid rlimit for the call to fill.
        let got = unsafe { libc::getrlimit(libc::RLIMIT_NPROC, &raw mut old) };
        assert_eq!(got, 0, "getrlimit");
        let new = libc::rlimit {
            rlim_cur: soft,
            rlim_max: old.rlim_max,
        };
        // SAFETY: `new` is a valid rlimit that outlives the call.
        let set = unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &raw const new) };
        assert_eq!(set, 0, "setrlimit");
        Self(old)
    }
}

impl Drop for Limit {
    #[expect(unsafe_code, reason = "setrlimit(2): std sets no process limit")]
    fn drop(&mut self) {
        // SAFETY: the rlimit read at the start, valid and outliving the call.
        unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &raw const self.0) };
    }
}

/// The filler: a copy of this test binary under a process limit of its
/// own, holding the user's count at it. Its group (it and every process it
/// holds) is killed when it drops.
struct Filler {
    lines: std::sync::mpsc::Receiver<String>,
    child: std::process::Child,
    _group: haest_core::testing::GroupGuard,
}

impl Drop for Filler {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Filler {
    /// Started, and back once the user's count is full.
    fn start(limit: u64) -> Self {
        let exe = std::env::current_exe().unwrap();
        let mut cmd = Command::new("bash");
        cmd.args(["-c", "ulimit -S -u \"$1\" && shift && exec \"$@\"", "fill"])
            .arg(limit.to_string())
            .arg(exe)
            .args([
                "--exact",
                "real::detach::tests::squeeze::in_a_copy_holders_fill_the_users_process_count",
                "--nocapture",
            ])
            .env(FILL, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = cmd.spawn().unwrap();
        let group = haest_core::testing::GroupGuard::new(child.id());
        let out = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let filler = Self {
            lines,
            child,
            _group: group,
        };
        let deadline = Instant::now() + LATE;
        let full = tokio::task::block_in_place(|| {
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                match filler.lines.recv_timeout(left) {
                    Ok(line) if line == FULL => return true,
                    Ok(_) => {}
                    Err(_) => return false,
                }
            }
            false
        });
        assert!(full, "the filler never filled the user's count");
        filler
    }
}

/// Run in the filler's copy ([`Filler`]): starts processes until the limit
/// refuses one, says [`FULL`], then keeps trying, so a process of the
/// user's that ends leaves no room for the job. A minute at most. Run on
/// its own (no [`FILL`]), it does nothing.
#[test]
fn in_a_copy_holders_fill_the_users_process_count() {
    use std::io::Write as _;

    if std::env::var_os(FILL).is_none() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut holders = Vec::new();
    let mut full = false;
    while Instant::now() < deadline {
        let holder = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match holder {
            Ok(h) => holders.push(h),
            Err(e) if e.raw_os_error() == Some(libc::EAGAIN) => {
                if !full {
                    println!("{FULL}");
                    let _ = std::io::stdout().flush();
                    full = true;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => panic!("the filler could not start a holder: {e}"),
        }
    }
}
