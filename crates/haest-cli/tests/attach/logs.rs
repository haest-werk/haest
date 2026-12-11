//! `haest ctl logs --follow` against a session that accepts and never
//! says hello (T36, T131): here, beside the stub sessions it needs.

use super::stub::Stub;
use super::*;

/// `ctl logs --follow` looks every tenth read (2 s) whether its session
/// still runs. A socket that accepts and never says hello fails that
/// look at the dial's bound (2 s), as a session gone does, so the follow
/// ends with the log shown, where the dial used to wait forever.
#[test]
fn ctl_logs_follow_ends_against_a_session_that_never_says_hello() {
    let home = Home::new("logs-mute");
    let dir = ControlDir::new("logsmute");
    let stub = Stub::mute(&dir, "stub-mute-logs");
    let logs = home.0.join(".local/share/haest/background");
    std::fs::create_dir_all(&logs).unwrap();
    let log = logs.join(format!("{}.log", stub.sid));
    std::fs::write(log, "what the session printed\n").unwrap();
    let flag = dir.flag();
    let mut follow = Reaped(
        home.command(&["ctl", "logs", stub.sid.as_str(), "--follow", flag.as_str()])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert!(
        follow.exits(Duration::from_secs(15)),
        "the follow never ended against a session that never says hello"
    );
    let followed = follow.wait_with_output().unwrap();
    assert!(followed.status.success(), "{:?}", followed.status);
    let shown = String::from_utf8_lossy(&followed.stdout);
    assert!(shown.contains("what the session printed"), "{shown}");
}
