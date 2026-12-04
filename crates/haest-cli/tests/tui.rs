//! `ui = "tui"`: the pane at a terminal (the test plays the terminal: it
//! answers the pane's questions about itself), and every run that never
//! draws it printing what it always printed.

#[path = "tui/size.rs"]
mod size;
mod support;

use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anvil_md::{Answer, Fence, StampOptions, parse};
use haest::mods::__private::anvil::unframed;
use serde_json::Value;
use support::{
    FakeModel, Home, LOCAL_KEY, Parent, Reply, bash,
    osc::states,
    pty::{Pty, keys_cooked, words},
    reaped::Reaped,
    stderr,
};

/// `haest --ui tui`'s flags, the model `local:m`.
const PANE: [&str; 6] = ["--ui", "tui", "-m", "local:m", "--workspace", "real"];

/// `haest --ui tui` with `args`, in a session of its own
/// ([`Home::command`]), its stdin, stdout and stderr on the terminal `end`.
fn pane_command(home: &Home, args: &[&str], end: &OwnedFd) -> Command {
    on_the_pane(home.command(&[&PANE[..], args].concat()), end)
}

/// `command` with its stdin, stdout and stderr on the terminal `end`.
fn on_the_pane(mut command: Command, end: &OwnedFd) -> Command {
    let on = || Stdio::from(end.try_clone().unwrap());
    command
        .env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(on())
        .stdout(on())
        .stderr(on());
    command
}

/// [`pane_command`] started; killed and reaped when dropped.
fn haest_in_the_pane(home: &Home, args: &[&str], end: &OwnedFd) -> Reaped {
    Reaped(pane_command(home, args, end).spawn().unwrap())
}

/// A terminal of `cols` by `rows`, as a window's is (a bare one has no size).
fn sized(cols: u16, rows: u16) -> (Pty, OwnedFd) {
    let (pty, end) = Pty::open();
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[expect(unsafe_code, reason = "ioctl(2) TIOCSWINSZ: the terminal's size")]
    // SAFETY: a valid descriptor, and a winsize that outlives the call.
    let set = unsafe { libc::ioctl(end.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
    assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
    (pty, end)
}

/// The terminal answers what the pane asks as it starts: it tells no
/// Shift+Enter apart, and its cursor is on row 3.
fn answer_the_panes_questions(pty: &mut Pty) {
    let asked = |q: &'static str| move |s: &str| s.contains(q);
    assert!(
        pty.wait_for(Duration::from_secs(30), asked("\x1b[c")),
        "the pane never asked about the keyboard:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[?62c");
    assert!(
        pty.wait_for(Duration::from_secs(10), asked("\x1b[6n")),
        "the pane never asked where the cursor is:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[3;1R");
}

/// Waits up to 20 s for `child` to exit; its code.
fn exit_code(child: &mut Reaped, pty: &Pty) -> Option<i32> {
    assert!(
        child.exits(Duration::from_secs(20)),
        "haest still runs 20 s later:\n{:?}",
        pty.screen()
    );
    child.wait().unwrap().code()
}

/// Waits up to `within` for `pid`, a child of this test, to stop: whether
/// it did (std's `try_wait` never says).
fn stopped(pid: i32, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        let mut status = 0;
        #[expect(unsafe_code, reason = "waitpid(2) with WUNTRACED: a stop")]
        // SAFETY: a pointer to one int, which outlives the call.
        let got = unsafe { libc::waitpid(pid, &raw mut status, libc::WUNTRACED | libc::WNOHANG) };
        if got == pid {
            return libc::WIFSTOPPED(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// The status row's hint, which only the pane draws: the pane is up.
const PANE_UP: &str = "Ctrl+J new line";

/// The terminal reads keys a line at a time and echoes them, as a shell
/// left it; and after the pane last set it up, it was told to take paste
/// plainly again and show the caret. That last write is waited for, up to
/// 2 s: haest may be gone before the test reads all it wrote.
fn left_as_it_was(end: &OwnedFd, pty: &Pty) {
    let restored = |s: &str| {
        s.rfind("\x1b[?2004h").is_some_and(|set_up| {
            let after = &s[set_up..];
            after.contains("\x1b[?2004l") && after.contains("\x1b[?25h")
        })
    };
    let told = pty.wait_for(Duration::from_secs(2), restored);
    let screen = pty.screen();
    assert!(told, "the terminal was not restored:\n{screen:?}");
    assert!(keys_cooked(end), "keys still raw:\n{screen:?}");
}

/// A turn in the pane: the line typed, the answer, then Ctrl+D quits with
/// the terminal as haest found it, the answer still on it.
#[test]
fn ctrl_d_quits_the_pane_and_leaves_the_terminal_as_it_was() {
    let home = Home::new("tui-quit");
    let model = FakeModel::new([Reply::Text("Hello from the pane".into())]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(&home, &[], &end);
    answer_the_panes_questions(&mut pty);
    pty.type_keys("say hello\r");
    // Written whole, spaces too: the scrollback's search finds it.
    let answered = pty.wait_for(Duration::from_secs(30), |s| {
        s.contains("Hello from the pane")
    });
    assert!(answered, "no answer:\n{:?}", pty.screen());
    // Typed while the turn may still end: it waits for the prompt's read.
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// Ctrl+C while a tool runs stops the turn, and haest goes on in the pane
/// (as in line mode); Ctrl+D then quits, the terminal as it was.
#[test]
fn ctrl_c_mid_turn_stops_the_turn_and_the_pane_goes_on() {
    let home = Home::new("tui-ctrl-c");
    let model = FakeModel::new([bash("sleep 20"), Reply::Text("never".into())]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(&home, &["--tools", "bash"], &end);
    answer_the_panes_questions(&mut pty);
    pty.type_keys("wait a while\r");
    let runs = pty.wait_for(Duration::from_secs(30), |s| s.contains("sleep 20"));
    assert!(runs, "the tool never ran:\n{:?}", pty.screen());
    pty.type_keys("\x03");
    let stopped = pty.wait_for(Duration::from_secs(15), |s| s.contains("interrupted"));
    assert!(stopped, "the turn was not stopped:\n{:?}", pty.screen());
    assert!(child.try_wait().unwrap().is_none(), "one Ctrl+C quit haest");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// haest in the pane in `home`, with bash; once `typed` gets the screen to
/// show `at`, the terminal goes away (its window closed): haest ends
/// within 2 s, as nobody can see or answer the pane any more.
fn hangs_up_at(home: &Home, typed: &str, at: &str) {
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(home, &["--tools", "bash"], &end);
    drop(end);
    answer_the_panes_questions(&mut pty);
    let up = pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP));
    assert!(up, "no pane:\n{:?}", pty.screen());
    pty.type_keys(typed);
    let there = pty.wait_for(Duration::from_secs(30), |s| s.contains(at));
    assert!(there, "never showed {at:?}:\n{:?}", pty.screen());
    let shown = pty.hang_up();
    assert!(
        child.exits(Duration::from_secs(2)),
        "haest runs on 2 s after its terminal went away:\n{shown:?}"
    );
}

/// A terminal that goes away ends haest, whether it waited for a line or
/// ran a turn. It never spins on a terminal that is gone.
#[test]
fn a_terminal_that_hangs_up_ends_haest() {
    for (name, typed, at) in [
        ("tui-hangup-idle", "", PANE_UP),
        ("tui-hangup-turn", "wait a while\r", "sleep 20"),
    ] {
        let home = Home::new(name);
        let model = FakeModel::new([bash("sleep 20"), Reply::Text("never".into())]);
        home.serve(&model);
        hangs_up_at(&home, typed, at);
    }
}

/// A terminal that goes away while an approval waits in the pane: haest
/// ends, and what it asked about has not run. That the approval gets no
/// answer is the app's test (`a_hang_up_at_an_approval_is_no_answer`):
/// here the interrupt that comes with it may end the turn first.
#[test]
fn a_terminal_that_hangs_up_at_an_approval_ends_haest() {
    let home = Home::new("tui-hangup-ask");
    // Outside the workspace: an approval is asked.
    let model = FakeModel::new([bash("rm -rf ../gone"), Reply::Text("done it".into())]);
    home.serve(&model);
    let gone = home.0.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    hangs_up_at(&home, "run it\r", "[N]o:");
    assert!(gone.exists(), "what the approval asked about ran");
}

/// SIGTERM, SIGHUP or SIGQUIT while the pane is up (a `kill`, a supervisor,
/// a window closed): haest ends at once, by that signal as ever, and leaves
/// the terminal as it found it.
#[test]
fn a_signal_that_ends_haest_leaves_the_terminal_as_it_was() {
    use std::os::unix::process::ExitStatusExt;

    for (name, sig) in [
        ("tui-sigterm", libc::SIGTERM),
        ("tui-sighup", libc::SIGHUP),
        ("tui-sigquit", libc::SIGQUIT),
    ] {
        let home = Home::new(name);
        let model = FakeModel::new(Vec::<Reply>::new());
        home.serve(&model);
        let (mut pty, end) = sized(80, 24);
        let mut child = haest_in_the_pane(&home, &[], &end);
        answer_the_panes_questions(&mut pty);
        assert!(
            pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP)),
            "{name}: no pane:\n{:?}",
            pty.screen()
        );
        assert!(child.signal(sig), "{name}: not sent");
        assert!(
            child.exits(Duration::from_secs(2)),
            "{name}: haest runs on 2 s later:\n{:?}",
            pty.screen()
        );
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(sig), "{name}: {status:?}");
        left_as_it_was(&end, &pty);
    }
}

/// Ctrl+Z in the pane stops haest as it stops it in line mode, the
/// terminal as haest found it meanwhile (the shell's); once it goes on
/// (SIGCONT, the shell's `fg`), the pane is set up and drawn again from
/// where the cursor is, without asking what the terminal can do again, and
/// works on.
#[test]
fn ctrl_z_stops_haest_and_it_goes_on_in_the_pane() {
    let home = Home::new("tui-ctrl-z");
    let model = FakeModel::new(Vec::<Reply>::new());
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    // A job of the tests' session: Ctrl+Z stops its group, never the test.
    let mut child = Reaped(on_the_pane(home.job(&PANE), &end).spawn().unwrap());
    answer_the_panes_questions(&mut pty);
    let pane = |s: &str| s.contains(PANE_UP);
    let up = pty.wait_for(Duration::from_secs(30), pane);
    assert!(up, "no pane:\n{:?}", pty.screen());
    let pid = i32::try_from(child.id()).unwrap();
    pty.type_keys("\x1a");
    let stop = stopped(pid, Duration::from_secs(10));
    assert!(stop, "Ctrl+Z did not stop haest:\n{:?}", pty.screen());
    left_as_it_was(&end, &pty);

    let before = pty.screen().len();
    let since = move |s: &str| s.get(before..).unwrap_or_default().to_owned();
    assert!(child.signal(libc::SIGCONT), "not sent");
    let asks = |s: &str| since(s).contains("\x1b[6n");
    let asked = pty.wait_for(Duration::from_secs(10), asks);
    assert!(
        asked,
        "never asked where the cursor is:\n{:?}",
        since(&pty.screen())
    );
    pty.type_keys("\x1b[6;1R");
    let drawn = pty.wait_for(Duration::from_secs(10), |s| pane(&since(s)));
    let again = since(&pty.screen());
    assert!(drawn, "the pane was not drawn again:\n{again:?}");
    assert!(again.contains("\x1b[?2004h"), "{again:?}");
    assert!(
        !again.contains("\x1b[c"),
        "asked the keyboard again:\n{again:?}"
    );
    assert!(!keys_cooked(&end), "keys not raw again:\n{again:?}");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// The pane tells the terminal what haest does as line mode does (OSC
/// 7501, `term_status = auto`): `working` through a turn, `blocked` while
/// an approval waits in the pane, `done` once it answered, and the record
/// cleared when Ctrl+D quits.
#[test]
fn the_pane_reports_its_status_to_the_terminal_as_line_mode_does() {
    let home = Home::new("tui-term-status");
    // Outside the workspace: an approval is asked.
    let model = FakeModel::new([bash("rm -rf ../gone"), Reply::Text("done it".into())]);
    home.serve(&model);
    let gone = home.0.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let (mut pty, end) = sized(80, 24);
    let mut child = Reaped(
        pane_command(&home, &["--tools", "bash"], &end)
            .env("TERM", "xterm-ghostty")
            .env("TERM_PROGRAM", "ghostty")
            .env("TERM_PROGRAM_VERSION", "1.2.3")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .spawn()
            .unwrap(),
    );
    answer_the_panes_questions(&mut pty);
    pty.type_keys("run it\r");
    let blocked = |s: &str| states(s).last().is_some_and(|l| l == "blocked:permission");
    let asked = pty.wait_for(Duration::from_secs(30), blocked);
    assert!(asked, "never blocked:\n{:?}", states(&pty.screen()));
    pty.type_keys("y\r");
    let done = |s: &str| states(s).last().is_some_and(|l| l == "done");
    let answered = pty.wait_for(Duration::from_secs(30), done);
    assert!(answered, "never done:\n{:?}", states(&pty.screen()));
    assert!(!gone.exists(), "the answer was not the yes typed");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    // Its last write, read.
    let cleared = |s: &str| states(s).last().is_some_and(|l| l == "clear");
    let read = pty.wait_for(Duration::from_secs(2), cleared);
    let seen = states(&pty.screen());
    assert!(read, "never cleared:\n{seen:?}");
    assert_eq!(
        seen.first().map(String::as_str),
        Some("working"),
        "{seen:?}"
    );
    let blocked = seen.iter().position(|s| s == "blocked:permission");
    assert!(
        blocked.is_some_and(|at| seen[at + 1] == "working"),
        "{seen:?}"
    );
    assert_eq!(seen[seen.len() - 2..], ["done", "clear"], "{seen:?}");
}

/// An ANVIL question in the answer is asked in the pane once the turn has
/// ended, as the line REPL asks it: the row typed there goes back as the
/// next user turn, exactly the crate's stamp; then the pane goes on.
#[test]
fn an_anvil_question_is_answered_in_the_pane() {
    const BLOCK: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";
    let home = Home::new("tui-anvil");
    let asking = Reply::Text(format!("Pick one.\n\n```anvil\n{BLOCK}\n```\n"));
    let model = FakeModel::new([asking, Reply::Text("Staging it is.".into())]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(&home, &["--anvil", "choice", "deploy"], &end);
    answer_the_panes_questions(&mut pty);
    // Drawn plain, the question's row is its words with the cursor moved
    // over the blanks between them.
    let question = ["Type", "1", "to", "2:"];
    let asked = pty.wait_for(Duration::from_secs(30), |s| {
        words(s).windows(question.len()).any(|w| w == question)
    });
    assert!(asked, "never asked:\n{:?}", pty.screen());
    pty.type_keys("2\r");
    let next = pty.wait_for(Duration::from_secs(30), |s| s.contains("Staging it is."));
    assert!(next, "no turn after the answer:\n{:?}", pty.screen());
    let sent = model.requests();
    assert_eq!(sent.len(), 2, "{:?}", pty.screen());
    let block = &parse(BLOCK, Fence::Complete).blocks[0];
    let pick = Answer::Pick(vec!["stage".into()]);
    let stamp = block.stamp(&pick, &StampOptions::new()).unwrap().to_xml();
    let content = &sent[1]["messages"].as_array().unwrap().last().unwrap()["content"];
    let turn: String = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    };
    assert_eq!(unframed(&turn), Some(stamp.as_str()), "{turn}");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// A terminal too small for the pane (a bare pseudo-terminal says it has no
/// size) gets the line prompt, and says why.
#[test]
fn a_terminal_too_small_for_the_pane_gets_lines_and_says_why() {
    let home = Home::new("tui-small");
    let model = FakeModel::new(Vec::<Reply>::new());
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut child = haest_in_the_pane(&home, &[], &end);
    let said = pty.wait_for(Duration::from_secs(30), |s| s.contains("too small"));
    assert!(said, "no note:\n{:?}", pty.screen());
    assert!(
        !pty.screen().contains("\x1b[?2004h\x1b[?u"),
        "the pane started"
    );
    // The line prompt, drawn once it asked where the cursor is (a key typed
    // before then would be read as the answer).
    let prompt = |s: &str| {
        s.split_once("too small")
            .is_some_and(|(_, p)| p.contains("❯ "))
    };
    let drawn = pty.wait_for(Duration::from_secs(10), prompt);
    assert!(drawn, "no line prompt:\n{:?}", pty.screen());
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
}

/// stderr sent elsewhere (`2>log`): what haest says there must reach it,
/// not the pane's rows, so the run gets the line prompt and says why.
#[test]
fn stderr_not_at_the_terminal_gets_lines_and_says_why() {
    let home = Home::new("tui-stderr");
    let model = FakeModel::new(Vec::<Reply>::new());
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let on = || Stdio::from(end.try_clone().unwrap());
    let mut child = Reaped(
        home.command(&["--ui", "tui", "-m", "local:m"])
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on())
            .stdout(on())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // The line prompt's `❯ `, or the pane's first question.
    let started = pty.wait_for(Duration::from_secs(30), |s| {
        s.contains("❯ ") || s.contains("\x1b[c")
    });
    assert!(started, "nothing started:\n{:?}", pty.screen());
    assert!(
        !pty.screen().contains("\x1b[?2004h\x1b[?u"),
        "the pane started:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    let mut said = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut said).unwrap();
    assert!(said.contains("stderr is not a terminal"), "{said:?}");
}

/// `-p`, `--json` and `--stdio` never draw the pane: with `ui = tui` set
/// they print what they always printed; only the `--ui tui` flag gets a
/// note why.
#[test]
fn runs_that_draw_lines_print_what_they_always_printed() {
    let run = |args: &[&str], vars: &[(&str, &str)]| {
        let home = Home::new("tui-lines");
        let model = FakeModel::new([Reply::Text("the answer".into())]);
        home.serve(&model);
        let vars = [&[LOCAL_KEY][..], vars].concat();
        home.haest(&[&["-m", "local:m"], args].concat(), &vars)
    };
    let plain = run(&["-p", "say it"], &[]);
    let set = run(&["-p", "say it"], &[("HAEST_UI", "tui")]);
    let flag = run(&["--ui", "tui", "-p", "say it"], &[]);
    assert_eq!(plain.stdout, set.stdout);
    assert_eq!(plain.stdout, flag.stdout);
    assert_eq!(stderr(&plain), stderr(&set), "a setting says nothing");
    assert!(stderr(&flag).contains("--ui tui"), "{}", stderr(&flag));

    // --json: the same frames, kind by kind (ids and times are the run's).
    let kinds = |out: &std::process::Output| -> Vec<String> {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["type"].to_string())
            .collect()
    };
    let plain = run(&["--json", "-p", "say it"], &[]);
    let set = run(&["--json", "-p", "say it"], &[("HAEST_UI", "tui")]);
    assert_eq!(kinds(&plain), kinds(&set));
    assert!(stderr(&set).is_empty(), "{}", stderr(&set));
}

/// `--stdio` with `ui = tui` set is driven as ever: no note among its
/// frames, and the turn's answer in them.
#[test]
fn stdio_with_ui_tui_set_is_driven_as_ever() {
    let home = Home::new("tui-stdio");
    let model = FakeModel::new([Reply::Text("over stdio".into())]);
    home.serve(&model);
    let mut parent = Parent::start_with(&home, &[], &[LOCAL_KEY, ("HAEST_UI", "tui")]);
    parent.turn("t1", "hi");
    let frames = parent.reply("t1");
    let (code, stderr) = parent.finish();
    let said: String = frames.iter().map(Value::to_string).collect();
    assert!(said.contains("over stdio"), "{said}");
    assert!(!said.contains("tui"), "{said}");
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!stderr.contains("tui"), "{stderr}");
}

/// `/theme dracula` in the pane draws its sample in Dracula's own colors
/// at once; Ctrl+D at its question goes back to `ansi` (the pane's accent
/// the terminal's cyan again), and haest goes on in the pane until a second
/// Ctrl+D quits, the terminal as it was.
#[test]
fn theme_in_the_pane_switches_and_ctrl_d_goes_back() {
    /// Dracula's green and its accent, 24-bit; the pane's `❯` in `ansi`'s
    /// accent, the terminal's cyan.
    const DRACULA_GREEN: &str = "38;2;80;250;123";
    const DRACULA_ACCENT: &str = "38;2;107;229;253";
    const ANSI_MARK: &str = "38;5;6;49m❯";
    let home = Home::new("tui-theme");
    let model = FakeModel::new([]);
    home.serve(&model);
    let (mut pty, end) = sized(100, 40);
    let mut command = pane_command(&home, &[], &end);
    command.env("COLORTERM", "truecolor");
    let mut child = Reaped(command.spawn().unwrap());
    answer_the_panes_questions(&mut pty);
    let up = pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP));
    assert!(up, "no pane:\n{:?}", pty.screen());
    pty.type_keys("/theme dracula\r");
    let sample = pty.wait_for(Duration::from_secs(30), |s| s.contains(DRACULA_GREEN));
    assert!(sample, "no sample in Dracula:\n{:?}", pty.screen());
    let since = pty.screen().len();
    pty.type_keys("\x04");
    let back = pty.wait_for(Duration::from_secs(30), |s| s[since..].contains(ANSI_MARK));
    let after = pty.screen()[since..].to_owned();
    assert!(back, "not back in ansi:\n{after:?}");
    assert!(!after.contains(DRACULA_ACCENT), "{after:?}");
    assert!(
        child.try_wait().unwrap().is_none(),
        "Ctrl+D at /theme quit haest"
    );
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}
