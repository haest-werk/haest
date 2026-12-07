//! The ways out of the pane, and the ways it stops for a while: Ctrl+D,
//! Ctrl+C mid-turn, a terminal that hangs up, a signal that ends haest,
//! and Ctrl+Z. Each leaves the terminal as haest found it.

use super::*;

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
    // Its process, not its row: the pane draws only the cells of a row that
    // changed, so the row's words may never be one run of bytes.
    let _sleep = tool_running(&child, "sleep 20");
    pty.type_keys("\x03");
    let stopped = pty.wait_for(Duration::from_secs(15), |s| s.contains("interrupted"));
    assert!(stopped, "the turn was not stopped:\n{:?}", pty.screen());
    assert!(child.try_wait().unwrap().is_none(), "one Ctrl+C quit haest");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// What a terminal of 80 by 24, the pane's in these tests, shows of
/// `screen`, row by row.
fn shown(screen: &str) -> String {
    let size = |n| std::num::NonZeroU16::new(n).unwrap();
    let mut terminal = vt100::Parser::new(size(24), size(80), 0);
    terminal.process(screen.as_bytes());
    terminal.screen().contents()
}

/// A line typed in the pane while a turn runs, and one half typed, then
/// Ctrl+C: the turn stops, and the composer opens on both, the line first,
/// unrun (T57). Without the Ctrl+C, the line runs as the next turn once
/// the first ends.
#[test]
fn ctrl_c_mid_turn_puts_the_lines_typed_back_in_the_composer_unrun() {
    for stop in [true, false] {
        let home = Home::new(&format!("tui-typed-back-{stop}"));
        let model = FakeModel::new([
            bash("until [ -e go ]; do sleep 0.05; done"),
            Reply::Text("first done".into()),
            Reply::Text("the typed line ran".into()),
        ]);
        home.serve(&model);
        let (mut pty, end) = sized(80, 24);
        let child = haest_in_the_pane(&home, &["--tools", "bash"], &end);
        answer_the_panes_questions(&mut pty);
        pty.type_keys("wait for go\r");
        let _tool = tool_running(&child, "until");
        pty.type_keys("typed ahead\r");
        pty.type_keys("half");
        if stop {
            pty.type_keys("\x03");
        } else {
            std::fs::File::create(home.0.join("w/go")).unwrap();
        }
        let done = |s: &str| {
            if stop {
                let rows = shown(s);
                rows.contains("interrupted")
                    && rows.contains("❯ typed ahead")
                    && rows.contains("half")
            } else {
                s.contains("the typed line ran")
            }
        };
        let seen = pty.wait_for(Duration::from_secs(30), done);
        assert!(seen, "stop {stop}:\n{}", shown(&pty.screen()));
        let asked = model.requests();
        let ran = asked.iter().any(|r| r.to_string().contains("typed ahead"));
        assert_eq!(ran, !stop, "stop {stop}: {asked:?}");
    }
}

/// Where haest is when its terminal goes away.
enum At {
    /// The screen shows this.
    Shown(&'static str),
    /// Its turn runs this command (seen as a process: the pane draws only
    /// the cells of a row that changed, so a row's words may never be one
    /// run of bytes).
    Running(&'static str),
}

/// haest in the pane in `home`, with bash; once `typed` gets it `at`
/// there, the terminal goes away (its window closed): haest ends within
/// 2 s, as nobody can see or answer the pane any more.
fn hangs_up_at(home: &Home, typed: &str, at: At) {
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(home, &["--tools", "bash"], &end);
    drop(end);
    answer_the_panes_questions(&mut pty);
    let up = pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP));
    assert!(up, "no pane:\n{:?}", pty.screen());
    pty.type_keys(typed);
    let _tool = match at {
        At::Shown(text) => {
            let there = pty.wait_for(Duration::from_secs(30), |s| s.contains(text));
            assert!(there, "never showed {text:?}:\n{:?}", pty.screen());
            None
        }
        At::Running(command) => Some(tool_running(&child, command)),
    };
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
        ("tui-hangup-idle", "", At::Shown(PANE_UP)),
        ("tui-hangup-turn", "wait a while\r", At::Running("sleep 20")),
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
    hangs_up_at(&home, "run it\r", At::Shown("[N]o:"));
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
