//! FIFO gates: a process a test started waits at one (`read -r _ < gate`)
//! until the test lets it go, so the test, not the clock, decides when it
//! goes on.

use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

/// Makes a FIFO (named pipe) at `path`, for its owner alone (0600).
///
/// # Panics
///
/// If it cannot be made (`path` is taken, or its dir is not there).
#[expect(unsafe_code, reason = "std cannot make a FIFO")]
pub fn mkfifo(path: &Path) {
    let c = CString::new(path.as_os_str().as_bytes()).expect("a path holds no NUL");
    // SAFETY: `c` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo {}", path.display());
}

/// Lets a reader or a writer stuck in `open()` on `fifo` go: a writer
/// finds a reader that leaves at once, a reader an empty pipe.
pub fn unblock_fifo(fifo: &Path) {
    let _reader = read_end(fifo);
    let _ = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(fifo);
}

/// A read end of `fifo`, opened without waiting for a writer.
fn read_end(fifo: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(fifo)
}

/// The write end of the FIFO `path`, once a reader opens it: the reader
/// waits in its `open()` until then, and reads what is written or, once
/// the end is dropped, its end. The open blocks until the reader comes,
/// so the wait ends at that event however late a loaded machine makes it;
/// `late` only bounds a reader that never comes.
///
/// Any open read end counts, even one whose reader has read its end and
/// not yet closed: a gate waited at again may let nobody new go. Give each
/// step a gate of its own.
///
/// It runs on a Tokio runtime with time enabled, and holds one thread of
/// the runtime's blocking pool while it waits. Dropped or timed out, it
/// lets that thread's open go before it returns, so the runtime's
/// shutdown, which waits for that thread, never hangs, as long as the
/// FIFO is still at `path` (it is let go through that path).
///
/// # Panics
///
/// If no reader has come within `late`, or the FIFO cannot be opened.
pub async fn waiting_at(path: &Path, late: Duration) -> File {
    let (done, opened) = mpsc::channel();
    let _let_go = LetGo {
        fifo: path.to_path_buf(),
        opened,
    };
    let opening = tokio::task::spawn_blocking({
        let path = path.to_path_buf();
        move || {
            let file = OpenOptions::new().write(true).open(path);
            let _ = done.send(());
            file
        }
    });
    tokio::time::timeout(late, opening)
        .await
        .unwrap_or_else(|_| panic!("nothing ever waited at {} in {late:?}", path.display()))
        .expect("the open's thread panicked")
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()))
}

/// Until [`waiting_at`]'s open has returned, its drop holds a read end of
/// the FIFO open, so that open returns however late its thread gets to it.
struct LetGo {
    fifo: PathBuf,
    opened: mpsc::Receiver<()>,
}

impl Drop for LetGo {
    fn drop(&mut self) {
        if let Err(mpsc::TryRecvError::Empty) = self.opened.try_recv() {
            let reader = read_end(&self.fifo);
            // The open returns once the reader is there; a thread that
            // never ran the open drops its sender, which ends this too.
            let _ = self.opened.recv();
            drop(reader);
        }
    }
}

#[cfg(test)]
mod tests {
    use futures::FutureExt as _;

    use super::*;

    /// A FIFO in the temp dir, removed when the test ends, passed or not.
    struct Fifo(PathBuf);

    impl Drop for Fifo {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A wait dropped while its open waits for a reader that never comes
    /// lets that open go: the runtime's drop, which waits for the
    /// blocking-pool thread holding it, returns. Dropped on a thread of
    /// its own, so a drop that hangs fails the test instead of hanging it.
    #[test]
    fn a_dropped_wait_lets_its_open_go() {
        let fifo = Fifo(std::env::temp_dir().join(format!(
            "haest-core-a_dropped_wait_lets_its_open_go-{}",
            std::process::id()
        )));
        let _ = std::fs::remove_file(&fifo.0);
        mkfifo(&fifo.0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            // Polled once, so its open is under way; then dropped.
            let wait = waiting_at(&fifo.0, Duration::from_secs(3600)).now_or_never();
            assert!(wait.is_none(), "nothing reads the FIFO");
        });
        let (dropped, done) = mpsc::channel();
        std::thread::spawn(move || {
            drop(runtime);
            let _ = dropped.send(());
        });
        done.recv_timeout(Duration::from_secs(30)).expect(
            "the runtime's drop still waits on the dropped wait's open: \
             the wait must let its open go when it is dropped",
        );
    }
}
