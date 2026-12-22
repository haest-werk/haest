use std::{
    io::Read,
    os::{
        fd::{AsRawFd, RawFd},
        unix::{fs::PermissionsExt, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

use haest_core::fs::Fs;

use super::*;
use crate::RealFs;

fn refused(lock: &io::Result<Option<FsLock>>) -> bool {
    lock.as_ref()
        .is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock)
}

/// This test binary, to run the one test `test` (of this module) alone.
fn rerun(test: &str) -> Command {
    let (_, module) = module_path!().split_once("::").unwrap();
    let mut run = Command::new(std::env::current_exe().unwrap());
    run.args([&format!("{module}::{test}"), "--exact"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    run
}

#[tokio::test]
async fn a_locked_file_is_refused_until_its_lock_drops() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.jsonl");
    std::fs::write(&file, "{}\n").unwrap();

    let held = RealFs.try_lock(&file).await.unwrap();
    assert!(held.is_some(), "the disk takes locks");
    let again = RealFs.try_lock(&file).await;
    assert!(refused(&again), "held in this process");
    drop(held);
    assert!(RealFs.try_lock(&file).await.unwrap().is_some());
}

/// A holder may remove its lock file: who opened it before gets no lock on
/// a file nobody finds any more.
#[test]
fn a_file_that_was_removed_is_no_longer_what_its_path_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.lock");
    let opened = File::create(&path).unwrap();
    assert!(names(&path, &opened).unwrap());
    std::fs::remove_file(&path).unwrap();
    assert!(!names(&path, &opened).unwrap());
    let _another = File::create(&path).unwrap();
    assert!(!names(&path, &opened).unwrap());
}

/// A child of this process, stopped between its fork and its exec until
/// this drops, as every spawn's child is for a moment: meanwhile it shares
/// every file this process had open at its fork, close-on-exec ones too.
struct Forked {
    gate: Option<io::PipeWriter>,
    spawned: Option<thread::JoinHandle<io::Result<Child>>>,
}

impl Forked {
    /// A child forked by the time this returns.
    #[expect(
        unsafe_code,
        reason = "pre_exec runs code in the forked child; std has no other way to stop it there"
    )]
    fn now() -> Self {
        let (mut forked, says) = io::pipe().unwrap();
        let (waits, gate) = io::pipe().unwrap();
        let fds = [says.as_raw_fd(), gate.as_raw_fd(), waits.as_raw_fd()];
        let mut child = Command::new("true");
        // SAFETY: the hook makes only async-signal-safe calls (write, close
        // and read) on fds the child got at its fork, and allocates nothing.
        unsafe { child.pre_exec(move || stopped(fds)) };
        let spawned = thread::spawn(move || {
            // The spawn returns once the child started `true`. The pipe ends
            // it needed go after, so a spawn that failed reads as EOF below.
            let child = child.spawn();
            drop((says, waits));
            child
        });
        forked.read_exact(&mut [0]).expect("the child never forked");
        Self {
            gate: Some(gate),
            spawned: Some(spawned),
        }
    }
}

/// Lets the child go on to start `true`, and waits for it.
impl Drop for Forked {
    fn drop(&mut self) {
        drop(self.gate.take());
        if let Some(Ok(Ok(mut child))) = self.spawned.take().map(thread::JoinHandle::join) {
            let _ = child.wait();
        }
    }
}

/// In the forked child: says it forked, lets go of its own copy of the
/// gate, and waits until the gate's last write end closes.
#[expect(
    unsafe_code,
    reason = "a forked child may make only async-signal-safe calls: libc's, not std's"
)]
fn stopped([says, gate, waits]: [RawFd; 3]) -> io::Result<()> {
    // SAFETY: one byte from a live buffer, to a pipe this child holds open.
    unsafe { libc::write(says, [1u8].as_ptr().cast(), 1) };
    // SAFETY: the child's own copy of the fd, which nothing else in it uses.
    unsafe { libc::close(gate) };
    let mut byte = 0u8;
    // SAFETY: into one live byte, from a pipe this child holds open.
    unsafe { libc::read(waits, (&raw mut byte).cast(), 1) };
    Ok(())
}

/// A lock dropped while a child of this process shares its file (every
/// spawn's child does, from its fork to its exec) is free at once: the next
/// holder is not refused for as long as the child takes to start.
#[tokio::test]
async fn a_dropped_lock_is_free_while_a_child_shares_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.lock");
    let held = RealFs.try_lock(&file).await.unwrap();
    assert!(held.is_some(), "the disk takes locks");

    let child = Forked::now();
    drop(held);
    let again = RealFs.try_lock(&file).await;
    drop(child);
    assert!(matches!(again, Ok(Some(_))), "{again:?}");
}

/// A lock file that is not there yet is made, for its owner alone
/// (0600), and held: a new session is held before its file is written.
#[tokio::test]
async fn a_missing_file_is_made_owner_only_and_held() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.lock");

    let held = RealFs.try_lock(&file).await.unwrap();
    assert!(held.is_some(), "the disk takes locks");
    let made = std::fs::metadata(&file).unwrap();
    assert!(made.is_file());
    assert_eq!(made.permissions().mode() & 0o777, 0o600);
    assert!(refused(&RealFs.try_lock(&file).await), "held");
}

/// A session file the human made read-only (0400) still locks, and
/// still keeps a second holder out.
#[tokio::test]
async fn a_read_only_file_still_locks() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();

    let held = RealFs.try_lock(&file).await.unwrap();
    assert!(held.is_some(), "the disk takes locks");
    assert!(refused(&RealFs.try_lock(&file).await), "held");
}

/// The errors a file system gives for a lock it never takes read as no
/// lock, so a run goes on without one rather than stop.
#[test]
fn a_lock_the_file_system_never_takes_is_no_lock() {
    for errno in [libc::ENOSYS, libc::ENOLCK, libc::EBADF] {
        let e = io::Error::from_raw_os_error(errno);
        assert!(takes_no_locks(&e), "errno {errno}");
    }
    assert!(!takes_no_locks(&io::Error::from_raw_os_error(
        libc::EWOULDBLOCK
    )));
}

/// Set in a run of this test binary that holds the file it names.
const HOLD: &str = "HAEST_TEST_HOLD_LOCK";

/// A process that dies holding a lock leaves the file free: a crash
/// never leaves a session locked.
#[tokio::test]
async fn a_lock_goes_with_the_process_that_held_it() {
    if let Some(file) = std::env::var_os(HOLD) {
        // The holder: hold the file, say so, wait to be killed.
        let file = PathBuf::from(file);
        let _held = RealFs.try_lock(&file).await.unwrap().unwrap();
        std::fs::write(file.with_extension("held"), "").unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("s.jsonl");
    std::fs::write(&file, "{}\n").unwrap();
    let mut holder = rerun("a_lock_goes_with_the_process_that_held_it")
        .env(HOLD, &file)
        .spawn()
        .unwrap();
    let held = async {
        while !file.with_extension("held").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(30), held).await;
    let refused_while_held = refused(&RealFs.try_lock(&file).await);
    holder.kill().unwrap();
    holder.wait().unwrap();

    waited.expect("the holder never held the file");
    assert!(refused_while_held, "another process holds it");
    let after = RealFs.try_lock(&file).await.unwrap();
    assert!(after.is_some(), "the lock went with the process");
}

/// Set in a run of this test binary that tries the lock on the file it
/// names, and leaves what became of it beside the file.
const TRY: &str = "HAEST_TEST_TRY_LOCK";

/// Names a directory on an NFS mount for the NFS test; unset, the test
/// passes without running.
const NFS_DIR: &str = "HAEST_TEST_NFS_DIR";

/// What a `try_lock` of `file` came to in another process: `held`,
/// `refused`, `none` (no lock) or the error.
fn try_in_another_process(test: &str, file: &Path) -> String {
    let tried = file.with_extension("tried");
    let _ = std::fs::remove_file(&tried);
    let ran = rerun(test).env(TRY, file).status().unwrap();
    assert!(ran.success(), "the other process failed: {ran}");
    std::fs::read_to_string(tried).unwrap()
}

/// On NFS a lock is taken, and keeps another process out until it
/// drops. The client takes an exclusive `flock` as a write lock on the
/// server and refused it on the file opened only to read (EIO on macOS,
/// EBADF on Linux), so no conversation with its data on NFS could start
/// or resume. (Two holders in one process are one lock owner on NFSv4,
/// so the second holder is another process.)
#[tokio::test]
async fn a_lock_on_nfs_keeps_another_process_out_until_it_drops() {
    let test = "a_lock_on_nfs_keeps_another_process_out_until_it_drops";
    if let Some(file) = std::env::var_os(TRY) {
        let file = PathBuf::from(file);
        let tried = match RealFs.try_lock(&file).await {
            Ok(Some(_)) => "held".to_owned(),
            Ok(None) => "none".to_owned(),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => "refused".to_owned(),
            Err(e) => format!("error: {e}"),
        };
        std::fs::write(file.with_extension("tried"), tried).unwrap();
        return;
    }
    let Some(nfs) = std::env::var_os(NFS_DIR) else {
        return;
    };
    let dir = tempfile::tempdir_in(nfs).unwrap();
    let file = dir.path().join("s.jsonl");
    std::fs::write(&file, "{}\n").unwrap();

    let held = RealFs.try_lock(&file).await;
    assert!(matches!(held, Ok(Some(_))), "{held:?}");
    assert_eq!(try_in_another_process(test, &file), "refused");
    drop(held);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut after = try_in_another_process(test, &file);
    while after == "refused" && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        after = try_in_another_process(test, &file);
    }
    assert_eq!(after, "held", "free once the lock dropped");
}
