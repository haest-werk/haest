//! A dial to a socket that accepts and never says `hello` fails in
//! the hello wait, never hangs.

use std::time::Duration;

use haest_wire::Access;

use super::{Dir, SocketDiscovery, connect_session};
use crate::TransportError;

/// A socket that accepts and never says hello: connecting fails in
/// `HELLO_WAIT` with [`TransportError::HelloTimeout`], never hangs.
#[tokio::test]
async fn a_socket_that_never_says_hello_times_out() {
    let dir = Dir::new("silent");
    std::fs::create_dir_all(&dir.0).unwrap();
    let socket = dir.0.join("s1.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let silent = SocketDiscovery {
        sid: "s1".into(),
        pid: u32::MAX,
        started_ms: 1,
        access: Access::Watch,
        socket: socket.clone(),
        detached: false,
    };
    std::fs::write(dir.0.join("s1.json"), serde_json::to_vec(&silent).unwrap()).unwrap();
    // Accept, hold until this test ends, say nothing.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let _release = &release;
    std::thread::spawn(move || {
        let _accepted = listener.accept();
        let _ = held.recv();
    });
    let connected =
        tokio::time::timeout(Duration::from_secs(5), connect_session(&dir.0, "s1")).await;
    assert!(
        matches!(connected, Ok(Err(TransportError::HelloTimeout))),
        "{connected:?}"
    );
}
