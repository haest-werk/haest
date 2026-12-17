use std::time::Duration;

use super::*;
use haest_core::testing::{mkfifo, unblock_fifo};

#[tokio::test]
async fn a_fifo_is_refused_at_once_never_waited_on() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("pipe");
    mkfifo(&fifo);
    let wait = Duration::from_secs(2);
    let read = tokio::time::timeout(wait, RealFs.read(&fifo)).await;
    unblock_fifo(&fifo);
    let head = tokio::time::timeout(wait, RealFs.read_head(&fifo, 10)).await;
    unblock_fifo(&fifo);
    assert!(matches!(read, Ok(Err(_))), "read: {read:?}");
    assert!(matches!(head, Ok(Err(_))), "read_head: {head:?}");
}

#[tokio::test]
async fn a_device_or_a_socket_is_refused_and_a_file_still_reads() {
    // /dev/null ends at once either way; /dev/zero never would.
    assert!(RealFs.read(Path::new("/dev/null")).await.is_err());
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("sock");
    let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    assert!(RealFs.read(&sock).await.is_err());
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    assert_eq!(RealFs.read(&file).await.unwrap(), b"hello");
    assert_eq!(RealFs.read_head(&file, 2).await.unwrap(), b"he");
    // A link to a device is the device.
    std::os::unix::fs::symlink("/dev/null", dir.path().join("null")).unwrap();
    assert!(RealFs.read(&dir.path().join("null")).await.is_err());
}

/// Only a file that is its path's alone: a symbolic link, a second
/// hard link, a FIFO and a directory are refused, never waited on.
#[tokio::test]
async fn a_plain_read_takes_only_a_file_with_one_name() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    assert_eq!(RealFs.read_plain(&file, 2).await.unwrap(), b"he");

    let refused = |e: io::Error| e.kind() == io::ErrorKind::InvalidInput;
    let symlink = dir.path().join("symlink");
    std::os::unix::fs::symlink(&file, &symlink).unwrap();
    let read = RealFs.read_plain(&symlink, 10).await;
    assert!(read.is_err_and(refused), "a symbolic link");
    let hard = dir.path().join("hard");
    std::fs::hard_link(&file, &hard).unwrap();
    assert!(
        RealFs.read_plain(&hard, 10).await.is_err_and(refused),
        "a hard link"
    );
    assert!(
        RealFs.read_plain(&file, 10).await.is_err_and(refused),
        "either name"
    );

    let fifo = dir.path().join("pipe");
    mkfifo(&fifo);
    let wait = Duration::from_secs(2);
    let read = tokio::time::timeout(wait, RealFs.read_plain(&fifo, 10)).await;
    unblock_fifo(&fifo);
    let kind = read.as_ref().map(|r| r.as_ref().map_err(io::Error::kind));
    assert!(
        matches!(kind, Ok(Err(io::ErrorKind::InvalidInput))),
        "a FIFO: {read:?}"
    );
    assert!(
        RealFs.read_plain(dir.path(), 10).await.is_err(),
        "a directory"
    );
}
