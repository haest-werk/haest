//! Ctrl+C on the `haest` binary: while no turn runs, while one runs at the
//! line prompt with lines typed ahead, and a supervisor's SIGINT to a
//! durable run. And the signals that end haest, which end the tools it runs
//! too.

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
    pty::{PROMPT_OPEN, Pty, modes},
    reaped::{Reaped, tool_running},
    session::in_the_foreground,
    stderr,
};

/// Lines typed at the line prompt's terminal while a turn runs, then
/// Ctrl+C: the turn stops, and the prompt opens on what was typed, each
/// line a paragraph, unrun (T57). Without the Ctrl+C, the turn ends and
/// the line typed ahead runs as the next turn, as ever.
#[test]
fn ctrl_c_mid_turn_puts_the_lines_typed_ahead_back_at_the_prompt_unrun() {
    for stop in [true, false] {
        let home = Home::new(&format!("interrupt-typed-ahead-{stop}"));
        let go = home.0.join("w/go");
        let model = FakeModel::new([
            bash("until [ -e go ]; do sleep 0.05; done"),
            Reply::Text("first done".into()),
            Reply::Text("the typed line ran".into()),
        ]);
        home.serve(&model);
        let (mut pty, end) = Pty::open();
        let on = || Stdio::from(end.try_clone().unwrap());
        let args = ["-w", "real", "--approvals=false", "--tools", "bash"];
        let mut command = home.command(&[&args[..], &["-m", "local:m"]].concat());
        command
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on())
            .stdout(on())
            .stderr(on());
        in_the_foreground(&mut command);
        let haest = Reaped(command.spawn().unwrap());
        drop(end);

        let prompt = pty.at_prompt(0, Duration::from_secs(30), "wait for go\r");
        assert!(prompt, "no prompt:\n{:?}", pty.screen());
        let _tool = tool_running(&haest, "until");
        pty.type_keys("typed ahead\rhalf");
        let since = pty.screen().len();
        if stop {
            pty.type_keys("\x03");
        } else {
            File::create(&go).unwrap();
        }
        // The prompt opens again, past what the terminal echoed as it was
        // typed: on the lines given back, or once the line typed ahead ran.
        let reopened = |s: &str| {
            let Some(at) = s.get(since..).and_then(|s| s.rfind(PROMPT_OPEN)) else {
                return false;
            };
            let (before, drawn) = s[since..].split_at(at);
            if stop {
                drawn.contains("typed ahead") && drawn.contains("half")
            } else {
                before.contains("the typed line ran")
            }
        };
        let opened = pty.wait_for(Duration::from_secs(30), reopened);
        assert!(opened, "stop {stop}:\n{:?}", pty.screen());
        let asked = model.requests();
        let ran = asked.iter().any(|r| r.to_string().contains("typed ahead"));
        assert_eq!(ran, !stop, "stop {stop}: {asked:?}\n{:?}", pty.screen());
        let _ = pty.hang_up();
    }
}

/// T57 B6: Ctrl+C while the human's line is still with a `prompt.submit`
/// hook (the session's turn has begun, the agent's has not): the session
/// stops, and the prompt opens on the line, unrun. Ctrl+C did nothing there
/// while no agent turn ran, and the line ran once the hook answered.
/// Without the Ctrl+C, the hook answers and the line runs.
#[test]
fn ctrl_c_before_a_turn_reads_the_line_gives_it_back_unrun() {
    for stop in [true, false] {
        let home = Home::new(&format!("interrupt-before-read-{stop}"));
        let (go, started) = (home.0.join("w/go"), home.0.join("w/started"));
        let model = FakeModel::new([Reply::Text("the held line ran".into())]);
        home.serve(&model);
        let (mut pty, end) = Pty::open();
        let on = || Stdio::from(end.try_clone().unwrap());
        let hook = r#"{ "prompt.submit" = [{ command = "touch started; until [ -e go ]; do sleep 0.05; done" }] }"#;
        let args = ["-w", "real", "--approvals=false", "--hooks", hook];
        let mut command = home.command(&[&args[..], &["-m", "local:m"]].concat());
        command
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on())
            .stdout(on())
            .stderr(on());
        in_the_foreground(&mut command);
        let _haest = Reaped(command.spawn().unwrap());
        drop(end);

        let prompt = pty.at_prompt(0, Duration::from_secs(30), "held line\r");
        assert!(prompt, "no prompt:\n{:?}", pty.screen());
        let deadline = Instant::now() + Duration::from_secs(30);
        while !started.exists() {
            assert!(Instant::now() < deadline, "no hook:\n{:?}", pty.screen());
            std::thread::sleep(Duration::from_millis(20));
        }
        let since = pty.screen().len();
        if stop {
            pty.type_keys("\x03");
        } else {
            File::create(&go).unwrap();
        }
        let reopened = |s: &str| {
            let Some(at) = s.get(since..).and_then(|s| s.rfind(PROMPT_OPEN)) else {
                return false;
            };
            let (before, drawn) = s[since..].split_at(at);
            if stop {
                drawn.contains("held line")
            } else {
                before.contains("the held line ran")
            }
        };
        let opened = pty.wait_for(Duration::from_secs(30), reopened);
        assert!(opened, "stop {stop}:\n{:?}", pty.screen());
        let asked = model.requests();
        let ran = asked.iter().any(|r| r.to_string().contains("held line"));
        assert_eq!(ran, !stop, "stop {stop}: {asked:?}\n{:?}", pty.screen());
        // The hook waits no more.
        File::create(&go).unwrap();
        let _ = pty.hang_up();
    }
}

/// Round 2 U-B1: with `wake_on_arrival = off`, a background job's end
/// waits while the prompt reads; the human types a line and presses Enter,
/// so what waited runs first, and they press Ctrl+C in that turn. The line
/// was typed before the stop and no turn read it: the prompt opens on it,
/// unrun. Without the Ctrl+C, the waiting turn ends and the line runs.
#[test]
fn ctrl_c_in_the_turn_that_waited_gives_back_the_line_typed_before_it() {
    for stop in [true, false] {
        let home = Home::new(&format!("interrupt-waited-{stop}"));
        let (job_go, go) = (home.0.join("w/job-go"), home.0.join("w/go"));
        let job = serde_json::json!({
            "command": "until [ -e job-go ]; do sleep 0.05; done",
            "description": "wait",
            "run_in_background": true,
        });
        let model = FakeModel::new([
            Reply::Tool("Bash".into(), job),
            Reply::Text("started a job".into()),
            bash("until [ -e go ]; do sleep 0.05; done"),
            Reply::Text("the job's turn done".into()),
            Reply::Text("the typed line ran".into()),
        ]);
        home.serve(&model);
        let (mut pty, end) = Pty::open();
        let on = || Stdio::from(end.try_clone().unwrap());
        let args = ["-w", "real", "--approvals=false", "--tools", "bash"];
        let mut command = home.command(&[&args[..], &["-m", "local:m", "start a job"]].concat());
        command
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .env("HAEST_WAKE_ON_ARRIVAL", "off")
            .stdin(on())
            .stdout(on())
            .stderr(on());
        in_the_foreground(&mut command);
        let haest = Reaped(command.spawn().unwrap());
        drop(end);

        let started = |s: &str| {
            s.find("started a job")
                .is_some_and(|at| s[at..].contains(PROMPT_OPEN))
        };
        let opened = pty.wait_for(Duration::from_secs(30), started);
        assert!(opened, "no prompt:\n{:?}", pty.screen());
        File::create(&job_go).unwrap();
        let waits = |s: &str| s.contains("haest takes it when you press Enter.");
        let arrived = pty.wait_for(Duration::from_secs(30), waits);
        assert!(arrived, "the job's end never waited:\n{:?}", pty.screen());
        pty.type_keys("my line\r");
        let _tool = tool_running(&haest, "until [ -e go ]");
        let since = pty.screen().len();
        if stop {
            pty.type_keys("\x03");
        } else {
            File::create(&go).unwrap();
        }
        let reopened = |s: &str| {
            let Some(at) = s.get(since..).and_then(|s| s.rfind(PROMPT_OPEN)) else {
                return false;
            };
            let (before, drawn) = s[since..].split_at(at);
            if stop {
                drawn.contains("my line")
            } else {
                before.contains("the typed line ran")
            }
        };
        let opened = pty.wait_for(Duration::from_secs(30), reopened);
        assert!(opened, "stop {stop}:\n{:?}", pty.screen());
        let asked = model.requests();
        let ran = asked.iter().any(|r| r.to_string().contains("my line"));
        assert_eq!(ran, !stop, "stop {stop}: {asked:?}\n{:?}", pty.screen());
        File::create(&go).unwrap();
        let _ = pty.hang_up();
    }
}

/// T57 B7: the line prompt keeps what is typed during a turn through a
/// Ctrl+C (`NOFLSH` on the terminal). A second Ctrl+C quits haest with 130
/// and leaves the terminal as haest found it: the shell it ran from gets
/// its Ctrl+C's flush back. With one Ctrl+C and Ctrl+D at the prompt, the
/// same.
#[test]
fn quitting_at_the_second_ctrl_c_puts_the_terminal_back() {
    for second in [true, false] {
        let home = Home::new(&format!("interrupt-quit-modes-{second}"));
        std::fs::write(home.0.join("w/hold.sh"), support::HOLD_SH).unwrap();
        let model = FakeModel::new([bash("sh hold.sh"), Reply::Text("held".into())]);
        home.serve(&model);
        let (mut pty, end) = Pty::open();
        let on = || Stdio::from(end.try_clone().unwrap());
        // A shell with jobs, as at a terminal: haest runs as its foreground
        // job, and after it the shell writes haest's exit code and the
        // terminal's modes.
        let script = r#"set -m; "$0" "$@"; echo $? > "$HOME/code"; stty -a > "$HOME/modes""#;
        let args = ["-w", "real", "--approvals=false", "--tools", "bash"];
        let mut command = home.shell(script, &[&args[..], &["-m", "local:m"]].concat());
        command
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on())
            .stdout(on())
            .stderr(on());
        in_the_foreground(&mut command);
        let mut shell = Reaped(command.spawn().unwrap());
        assert!(!modes(&end).c_lflag & libc::NOFLSH != 0, "before haest");

        let prompt = pty.at_prompt(0, Duration::from_secs(30), "hold\r");
        assert!(prompt, "no prompt:\n{:?}", pty.screen());
        let held = home.0.join("w/held");
        let holds = pty.wait_for(Duration::from_secs(30), |_| held.exists());
        assert!(holds, "the call never ran:\n{:?}", pty.screen());
        assert!(
            modes(&end).c_lflag & libc::NOFLSH != 0,
            "kept while a turn runs"
        );
        let since = pty.screen().len();
        pty.type_keys("\x03");
        let quit = "Ctrl+C again to quit";
        let said = pty.wait_for(Duration::from_secs(10), |s| s[since..].contains(quit));
        assert!(said, "{:?}", &pty.screen()[since..]);
        if second {
            pty.type_keys("\x03");
        } else {
            let at = pty.screen().len();
            let opened = pty.at_prompt(at, Duration::from_secs(30), "\x04");
            assert!(opened, "no prompt after the stop:\n{:?}", pty.screen());
        }
        let exited = shell.exits(Duration::from_secs(20));
        assert!(exited, "still running:\n{:?}", pty.screen());
        let read = |name| std::fs::read_to_string(home.0.join(name)).unwrap_or_default();
        let code = if second { "130" } else { "0" };
        assert_eq!(read("code").trim(), code, "{:?}", pty.screen());
        let flushes = read("modes").split_whitespace().any(|m| m == "-noflsh");
        assert!(
            flushes,
            "second {second}: NOFLSH left on:\n{}",
            read("modes")
        );
        drop(end);
        let _ = pty.hang_up();
    }
}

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
