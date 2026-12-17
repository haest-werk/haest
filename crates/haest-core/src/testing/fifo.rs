//! FIFO gates: a process a test started waits at one (`read -r _ < gate`)
//! until the test lets it go, so the test, not the clock, decides when it
//! goes on.

use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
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
pub fn release(fifo: &Path) {
    let end = |read| {
        OpenOptions::new()
            .read(read)
            .write(!read)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
    };
    let reader = end(true);
    let _ = end(false);
    drop(reader);
}

/// The write end of the FIFO `path`, once a reader opens it: the reader
/// waits in its `open()` until then, and reads what is written or, once
/// the end is dropped, its end. The open blocks until the reader comes,
/// so the wait ends at that event however late a loaded machine makes it;
/// `late` only bounds a reader that never comes.
///
/// # Panics
///
/// If no reader has come within `late` (the open is let go first,
/// [`release`], so the test ends instead of hanging), or the FIFO cannot
/// be opened.
pub async fn waiting_at(path: &Path, late: Duration) -> File {
    let opening = tokio::task::spawn_blocking({
        let path = path.to_path_buf();
        move || OpenOptions::new().write(true).open(path)
    });
    let Ok(opened) = tokio::time::timeout(late, opening).await else {
        release(path);
        panic!("nothing ever waited at {} in {late:?}", path.display());
    };
    let opened = opened.expect("the open's thread panicked");
    opened.unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()))
}
