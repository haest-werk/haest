//! A control dir too deep for a socket's path (a socket address has room
//! for about 100 bytes; a `--data-dir` deep in a project has more): the
//! session is served all the same, from a short path both sides work out
//! from the dir, and reached through the dir as before.

use std::{os::unix::fs::PermissionsExt, path::PathBuf};

use haest_wire::{Origin, Request};

use super::{SocketDiscovery, UnixSocket, connect_session, running_sessions};
use crate::{
    Grant,
    testing::{answers, hub, session},
};

/// A dir whose own path is `len` bytes, under /tmp; gone at the end.
struct Deep(PathBuf, PathBuf);

impl Deep {
    fn new(name: &str, len: usize) -> Self {
        let top = PathBuf::from(format!("/tmp/hx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let mut dir = top.clone();
        while dir.as_os_str().len() < len {
            let room = len - dir.as_os_str().len() - 1;
            dir.push("d".repeat(room.min(60)));
        }
        assert_eq!(dir.as_os_str().len(), len);
        Self(dir, top)
    }
}

impl Drop for Deep {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[tokio::test]
async fn a_control_dir_too_deep_for_a_socket_path_is_served_and_reached() {
    let deep = Deep::new("deep", 141);
    let (s, _) = session(&answers(&[]), hub());
    let attached = UnixSocket::new(&deep.0)
        .attach(s, Grant::watch(Origin::Agent))
        .expect("served from a dir 141 bytes deep");

    let found = running_sessions(&deep.0).await;
    assert_eq!(found.len(), 1, "found through its dir");
    let mut peer = connect_session(&deep.0, "s1").await.unwrap();
    let now = peer.call(Request::Snapshot, |_| {}).await.unwrap().unwrap();
    assert_eq!(now["model"], "scripted:m");

    // The socket is where its discovery file says: short, in a dir that is
    // the user's alone.
    let file = std::fs::read(deep.0.join("s1.json")).unwrap();
    let said: SocketDiscovery = serde_json::from_slice(&file).unwrap();
    assert!(
        said.socket.as_os_str().len() < 100,
        "{}",
        said.socket.display()
    );
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(said.socket.parent().unwrap()), 0o700);
    assert_eq!(mode(&said.socket), 0o600);

    attached.detach();
    for _ in 0..500 {
        if !said.socket.exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the short socket outlived the session");
}

/// A control dir whose path as the host spells it is too long for a
/// socket, though its real path (it is reached through a link) fits: it is
/// served, at the short path.
#[tokio::test]
async fn a_control_dir_spelled_too_long_through_a_link_is_served() {
    let top = PathBuf::from(format!("/tmp/hx-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&top);
    let real = top.join("ctl");
    std::fs::create_dir_all(&real).unwrap();
    let link = top.join("l".repeat(120));
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (s, _) = session(&answers(&[]), hub());
    let attached = UnixSocket::new(&link).attach(s, Grant::watch(Origin::Agent));
    let said = attached
        .as_ref()
        .err()
        .map(|e| haest_core::error::report(e));
    if let Ok(attached) = attached {
        attached.detach();
    }
    let _ = std::fs::remove_dir_all(&top);
    assert_eq!(said, None, "spelled {} bytes", link.as_os_str().len() + 8);
}
