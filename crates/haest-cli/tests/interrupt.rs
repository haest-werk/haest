//! Ctrl+C on the `haest` binary: while no turn runs, and a supervisor's
//! SIGINT to a durable run. And the signals that end haest, which end the
//! tools it runs too.

mod support;

use std::{
    fs::File,
    io::{BufRead, BufReader},
    process::Stdio,
    sync::mpsc,
    time::{Duration, Instant},
};

use support::{
    FakeModel, Home, LOCAL_KEY, Reply, bash,
    reaped::{Reaped, tool_running},
    stalled::Stalled,
    stderr,
};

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
    let mut child = Reaped(
        home.command(&["--mods", "-p", "/wait"])
            .env("OPENROUTER_API_KEY", "k")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );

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
            Err(_) => panic!("the command never ran: {seen:?}"),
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
        assert!(
            std::time::Instant::now() <= deadline,
            "still running 10 s after Ctrl+C: {seen:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(130), "{status:?}: {seen:?}");
}

/// One Ctrl+C while the answer streams stops the turn: haest listens for it
/// all along, not only between the frames the answer makes. Five runs, as
/// one lost Ctrl+C is a race.
#[test]
fn one_ctrl_c_stops_a_turn_while_its_answer_streams() {
    let model = Stalled::chatty("word ", Duration::from_millis(1));
    for run in 0..5 {
        let home = Home::new(&format!("interrupt-streaming-{run}"));
        home.serve_at(&model.url());
        let out = home.0.join("out.txt");
        let mut child = Reaped(
            home.command(&["-p", "go", "-m", "local:m"])
                .env(LOCAL_KEY.0, LOCAL_KEY.1)
                .stdin(Stdio::null())
                .stdout(File::create(&out).unwrap())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let said = || std::fs::read_to_string(&out).unwrap_or_default();
        let deadline = Instant::now() + Duration::from_secs(30);
        while said().matches("word").count() < 20 {
            assert!(
                Instant::now() < deadline,
                "run {run}: no answer: {:?}",
                said()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(child.signal(libc::SIGINT), "run {run}: not sent");
        assert!(
            child.exits(Duration::from_secs(10)),
            "run {run}: one Ctrl+C did not stop the turn"
        );
    }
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
    let mut child = Reaped(
        home.command(&[&args[..], &["-p", "go", "-m", "local:m"]].concat())
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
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

/// `sig` ends haest while its turn runs `sleep 300`. The tool has a
/// process group of its own, which the signal does not reach, so haest
/// ends it on its way out: it is gone within the second haest gives what
/// it puts back before a signal's end, and a margin.
fn ending_haest_ends_its_tool(name: &str, sig: i32) {
    let home = Home::new(name);
    let model = FakeModel::new([bash("sleep 300"), Reply::Text("slept".into())]);
    home.serve(&model);
    let args = [
        "-w",
        "real",
        "--approvals=false",
        "--tools",
        "bash",
        "-p",
        "sleep",
        "-m",
        "local:m",
    ];
    let log = home.0.join("err.log");
    let mut haest = Reaped(
        home.command(&args)
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::null())
            .stderr(File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let sleep = tool_running(&haest, "sleep 300");
    assert!(sleep.0.runs(), "the sleep is not haest's: {:?}", sleep.0);
    assert!(haest.signal(sig));
    let sent = Instant::now();
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        haest.exits(Duration::from_secs(10)),
        "haest still runs 10 s after signal {sig}:\n{}",
        said()
    );
    let within = sent + Duration::from_secs(3);
    while sleep.0.now().is_some() && Instant::now() < within {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        sleep.0.now(),
        None,
        "the tool outlived haest (signal {sig}):\n{}",
        said()
    );
}

#[test]
fn sigterm_ends_the_tool_haest_runs() {
    ending_haest_ends_its_tool("tool-term", libc::SIGTERM);
}

#[test]
fn sighup_ends_the_tool_haest_runs() {
    ending_haest_ends_its_tool("tool-hup", libc::SIGHUP);
}
