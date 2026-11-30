//! Ctrl+C on the `haest` binary: while no turn runs, and a supervisor's
//! SIGINT to a durable run.

mod support;

use std::{
    io::{BufRead, BufReader},
    process::Stdio,
    sync::mpsc,
    time::Duration,
};

use support::{FakeModel, Home, LOCAL_KEY, Reply, bash, stderr};

/// A mod's slash command whose promise never settles: Ctrl+C gives it up, and
/// print mode exits with the shell's 130 rather than waiting for good.
#[test]
fn ctrl_c_gives_up_a_slash_command_that_never_answers() {
    let home = Home::new("interrupt-command");
    let mods = home.0.join(".config/haest/mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(
        mods.join("wait.js"),
        "export default function (haest) {\n  haest.command('wait', () => {\n    haest.notice('waiting')\n    return new Promise(() => {})\n  })\n}\n",
    )
    .unwrap();
    let mut child = home
        .command(&["--mods", "-p", "/wait"])
        .env("OPENROUTER_API_KEY", "k")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // The command runs once its notice is out.
    let (said, lines) = mpsc::channel();
    let stderr = BufReader::new(child.stderr.take().unwrap());
    std::thread::spawn(move || {
        for line in stderr.lines().map_while(Result::ok) {
            let _ = said.send(line);
        }
    });
    let mut seen = Vec::new();
    while !seen.iter().any(|l: &String| l.contains("waiting")) {
        match lines.recv_timeout(Duration::from_secs(30)) {
            Ok(line) => seen.push(line),
            Err(_) => {
                let _ = child.kill();
                panic!("the command never ran: {seen:?}");
            }
        }
    }

    let interrupted = std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(interrupted.success());
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!("still running 10 s after Ctrl+C: {seen:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(130), "{status:?}: {seen:?}");
}

/// SIGINT to a `-p` run whose stdin is not a terminal comes from a
/// supervisor (a CI cancel, `timeout -s INT`), not a person: its durable
/// turn is suspended, not ended, and a resume goes on with it.
#[test]
fn sigint_with_no_terminal_suspends_a_durable_print_run() {
    let home = Home::new("interrupt-supervised");
    let model = FakeModel::new([bash("sleep 20"), Reply::Text("went on".into())]);
    home.serve(&model);
    let args = [
        "--durable",
        "-w",
        "real",
        "--approvals=false",
        "--tools",
        "bash",
    ];
    let mut child = home
        .command(&[&args[..], &["-p", "go", "-m", "local:m"]].concat())
        .env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while model.requests().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // The shell command runs now.
    std::thread::sleep(Duration::from_millis(700));
    let pid = child.id().to_string();
    let mut interrupt = std::process::Command::new("kill");
    let sent = interrupt.args(["-INT", &pid]).status().unwrap();
    assert!(sent.success());
    let stopped = child.wait().unwrap();
    assert_ne!(stopped.code(), Some(0), "{stopped:?}");
    let file = std::fs::read_to_string(&home.sessions()[0]).unwrap();
    assert!(
        !file.contains("\"type\":\"run_end\""),
        "suspended, not ended"
    );

    let id = home.sessions()[0]
        .file_stem()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let resume = [&args[..], &["--resume", &id, "-p", "-m", "local:m"]].concat();
    let out = home.haest(&resume, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("went on"));
}
