//! The wait before `haest attach`'s first frame (T36, T131): keys typed
//! meanwhile wait for that frame, never longer than `ANSWER_WAIT`, and
//! Ctrl+C ends the attach anywhere in it (the pick, the dial, the
//! terminal's colour query, the snapshot, the wait for the frame).

use std::{process::Command, time::Instant};

use super::stub::{Stub, echo, echo_held_off};
use super::*;
use crate::support::{pty::Answer, reaped::tool_running_under};

/// How soon Ctrl+C before the first frame ends `haest attach`: under the
/// dial's 2 s, the shortest bound of the wait it ends. It ends within
/// 400 ms here (2026-12-11).
const CTRL_C_WAIT: Duration = Duration::from_millis(1500);

/// The terminal's colour query, as haest asks it: OSC 11, then DA1.
const COLOURS_ASKED: &str = "\x1b]11;?\x1b\\\x1b[c";

/// Whether `haest attach` asks the terminal its colours as it starts.
#[derive(Clone, Copy)]
enum Colours {
    /// `NO_COLOR`: it does not.
    Off,
    /// 24-bit: it does, where it is in the terminal's foreground.
    Asked,
}

/// `haest attach <args>` on the terminal `end`, seated as `seat` says
/// (in the foreground, a typed Ctrl+C reaches it as SIGINT).
fn attach(
    home: &Home,
    dir: &ControlDir,
    args: &[&str],
    end: &OwnedFd,
    seat: Seat,
    colours: Colours,
) -> Reaped {
    let mut command = seated_command(home, dir, &[&["attach"], args].concat(), end, seat);
    match colours {
        Colours::Off => command.env("NO_COLOR", "1"),
        Colours::Asked => command.env("COLORTERM", "truecolor"),
    };
    Reaped(command.spawn().unwrap())
}

/// Waits until attach holds the keys for the first frame: the snapshot
/// is in (the stub saw the request after it), and ECHO is off.
fn in_the_hold(stub: &Stub, end: &OwnedFd, pty: &Pty) {
    assert!(stub.saw("inventory", EXIT_WAIT), "{:?}", stub.seen());
    assert!(!echo(end), "ECHO is not held off:\n{}", pty.screen());
}

/// Ctrl+C typed now ends `child` within `within`, with Ctrl+C's exit
/// (130). The terminal's modes cannot be read back here: it goes with the
/// session that led it ([`sigint_ends_attach_and_puts_echo_back`] reads
/// them).
fn ctrl_c_ends(pty: &mut Pty, child: &mut Reaped, within: Duration) {
    pty.type_keys("\x03");
    ended_by_ctrl_c(pty, child, within);
}

/// `child` ends within `within` of now, with Ctrl+C's exit (130).
fn ended_by_ctrl_c(pty: &Pty, child: &mut Reaped, within: Duration) {
    let pressed = Instant::now();
    assert!(
        child.exits(within),
        "Ctrl+C did not end attach within {within:?}:\n{}",
        pty.screen()
    );
    let status = child.0.wait().unwrap();
    assert_eq!(
        status.code(),
        Some(130),
        "ended {:?} after Ctrl+C, but not by it: {status:?}\n{}",
        pressed.elapsed(),
        pty.screen()
    );
}

/// Ctrl+C while the dial waits for a wedged session's hello (2 s) ends
/// attach at once, named or picked as the one background session here.
#[test]
fn ctrl_c_ends_an_attach_whose_session_never_says_hello() {
    for (named, name) in [(true, "atmute"), (false, "atmutepick")] {
        let home = Home::new("attach-mute");
        let dir = ControlDir::new(name);
        let stub = Stub::mute(&dir, "stub-mute");
        let (mut pty, end) = Pty::open();
        let args: &[&str] = if named { &[stub.sid.as_str()] } else { &[] };
        let mut child = attach(&home, &dir, args, &end, Seat::Foreground, Colours::Off);
        assert!(echo_held_off(&end), "no hold:\n{}", pty.screen());
        ctrl_c_ends(&mut pty, &mut child, CTRL_C_WAIT);
    }
}

/// SIGINT while keys are held for the first frame (sent, as no terminal
/// leads this attach) ends it, and the terminal it leaves echoes again.
#[test]
fn sigint_ends_attach_and_puts_echo_back() {
    let home = Home::new("attach-sigint");
    let dir = ControlDir::new("atsigint");
    let stub = Stub::start(&dir, "stub-sigint");
    let (pty, end) = Pty::open();
    let args = [stub.sid.as_str()];
    let mut child = attach(&home, &dir, &args, &end, Seat::Detached, Colours::Off);
    assert!(echo_held_off(&end), "no hold:\n{}", pty.screen());
    assert!(child.signal(libc::SIGINT), "attach was gone before SIGINT");
    ended_by_ctrl_c(&pty, &mut child, CTRL_C_WAIT);
    assert!(echo(&end), "ECHO was left off:\n{}", pty.screen());
}

/// Ctrl+C while attach waits for the session's snapshot ends it, and
/// while it waits for the first frame, the snapshot answered.
#[test]
fn ctrl_c_ends_an_attach_waiting_for_the_session() {
    for (snapshot, asked, name) in [
        (false, "snapshot", "atsnap"),
        (true, "inventory", "atframe"),
    ] {
        let home = Home::new("attach-wait-ctrl-c");
        let dir = ControlDir::new(name);
        let stub = Stub::start(&dir, "stub-wait");
        if snapshot {
            stub.open_snapshot();
        }
        let (mut pty, end) = Pty::open();
        let args = [stub.sid.as_str()];
        let mut child = attach(&home, &dir, &args, &end, Seat::Foreground, Colours::Off);
        assert!(
            stub.saw(asked, EXIT_WAIT),
            "never asked {asked}: {:?}",
            stub.seen()
        );
        ctrl_c_ends(&mut pty, &mut child, CTRL_C_WAIT);
    }
}

/// Ctrl+C typed while attach asks the terminal its colours is read with
/// the answer, in raw mode, and sent on once the modes are back: it ends
/// attach as anywhere else in the wait (the query waits up to 1 s for an
/// answer this terminal never gives).
#[test]
fn ctrl_c_typed_during_the_colour_query_ends_attach() {
    let home = Home::new("attach-colours-ctrl-c");
    let dir = ControlDir::new("atcolctrlc");
    let stub = Stub::start(&dir, "stub-colours");
    let (mut pty, end) = Pty::open();
    let args = [stub.sid.as_str()];
    let mut child = attach(&home, &dir, &args, &end, Seat::Foreground, Colours::Asked);
    let asked = pty.wait_for(EXIT_WAIT, |s| s.contains(COLOURS_ASKED));
    assert!(asked, "the colours were never asked:\n{:?}", pty.screen());
    ctrl_c_ends(&mut pty, &mut child, CTRL_C_WAIT + Duration::from_secs(1));
}

/// Keys typed before `haest attach`'s first frame is drawn wait for
/// that frame: the line they make is read below the history it was
/// typed against, never above it, and never echoed above it either
/// (T36). The stub session holds its events reply until the keys are
/// typed, so the wait is as long as the test needs: no race. An echo or
/// a read before the frame would put the line above it.
#[test]
fn keys_typed_at_attach_wait_for_the_first_frame() {
    let home = Home::new("attach-first-frame");
    let dir = ControlDir::new("atfirstframe");
    let stub = Stub::start(&dir, "stub-early");
    stub.open_snapshot();
    let (mut pty, end) = Pty::open();
    let args = [stub.sid.as_str()];
    let mut child = attach(&home, &dir, &args, &end, Seat::Detached, Colours::Off);
    in_the_hold(&stub, &end, &pty);
    pty.type_keys("marker line\n");
    stub.open_events();
    below_the_first_frame(&pty, "marker line");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// As [`keys_typed_at_attach_wait_for_the_first_frame`], with the
/// terminal asked its colours as attach starts (no `NO_COLOR`, in the
/// terminal's foreground): its raw read and the hold come and go in turn,
/// and the line typed once the query is done still waits for the frame.
#[test]
fn keys_typed_after_the_colour_query_wait_for_the_first_frame() {
    let home = Home::new("attach-colours");
    let dir = ControlDir::new("atcolours");
    let stub = Stub::start(&dir, "stub-colours");
    let dark = "\x1b]11;rgb:0000/0000/0000\x1b\\\x1b[?62;22c";
    let (mut pty, end) = Pty::answering(&[(COLOURS_ASKED, Answer::Text(dark))]);
    let args = [stub.sid.as_str()];
    let mut child = attach(&home, &dir, &args, &end, Seat::Foreground, Colours::Asked);
    // The snapshot is asked once the colour query is done.
    assert!(stub.saw("snapshot", EXIT_WAIT), "{:?}", stub.seen());
    assert!(pty.screen().contains(COLOURS_ASKED), "{:?}", pty.screen());
    assert!(!echo(&end), "ECHO is not held off:\n{}", pty.screen());
    pty.type_keys("marker line\n");
    stub.open_snapshot();
    stub.open_events();
    below_the_first_frame(&pty, "marker line");
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// A session that never sends the first frame holds the keys typed
/// meanwhile no longer than `ANSWER_WAIT` (10 s): then the prompt reads
/// them, and the line they make reaches the session.
#[test]
fn keys_held_for_a_first_frame_that_never_comes_go_in_after_the_wait() {
    let home = Home::new("attach-no-frame");
    let dir = ControlDir::new("atnoframe");
    let stub = Stub::start(&dir, "stub-no-frame");
    stub.open_snapshot();
    let (mut pty, end) = Pty::open();
    let args = [stub.sid.as_str()];
    let mut child = attach(&home, &dir, &args, &end, Seat::Detached, Colours::Off);
    in_the_hold(&stub, &end, &pty);
    pty.type_keys("marker line\n");
    assert!(
        stub.saw("turn", Duration::from_secs(20)),
        "the held line never went in: {:?}\n{}",
        stub.seen(),
        pty.screen()
    );
    pty.type_keys("/detach\n");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}

/// Ctrl+Z typed while the keys are held stops nothing then: the
/// terminal's suspend key is off for the hold, so no shell takes the
/// terminal back with ECHO held off. The key waits with the others:
/// attach draws the first frame, and the prompt then reads it and stops
/// attach, as Ctrl+Z at the prompt does. attach runs as a job of a shell
/// with job control (`set -m`), as typed at one: a job's group has a
/// parent in the terminal's session, so the terminal's stop reaches it
/// (the group of a session's own leader would ignore it).
#[test]
fn ctrl_z_typed_during_the_hold_stops_attach_only_at_the_prompt() {
    let home = Home::new("attach-ctrl-z");
    let dir = ControlDir::new("atctrlz");
    let stub = Stub::start(&dir, "stub-ctrl-z");
    stub.open_snapshot();
    let (mut pty, end) = Pty::open();
    let flag = dir.flag();
    let args = ["attach", stub.sid.as_str(), flag.as_str()];
    let mut shell = home.shell(r#"set -m; "$0" "$@""#, &args);
    on_terminal(&mut shell, &end, Seat::Foreground);
    let shell = Reaped(shell.env("NO_COLOR", "1").spawn().unwrap());
    let haest = tool_running_under(i32::try_from(shell.id()).unwrap(), "attach");
    in_the_hold(&stub, &end, &pty);
    pty.type_keys("\x1a");
    assert!(!stopped(haest.0.pid), "Ctrl+Z stopped attach in the hold");
    assert!(!echo(&end), "ECHO is not held off:\n{}", pty.screen());
    stub.open_events();
    let drawn = pty.wait_for(EXIT_WAIT, |s| s.contains("Attached to"));
    assert!(drawn, "no first frame:\n{}", pty.screen());
    let deadline = Instant::now() + EXIT_WAIT;
    while !stopped(haest.0.pid) {
        let waited = Instant::now() < deadline;
        assert!(
            waited,
            "the prompt never read the held Ctrl+Z:\n{}",
            pty.screen()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether process `pid` is stopped now, as `ps` says.
fn stopped(pid: i32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim_start()
        .starts_with('T')
}

/// Waits until `pty` shows `typed` below the stub's history, and never
/// above it.
fn below_the_first_frame(pty: &Pty, typed: &str) {
    let below = pty.wait_for(Duration::from_secs(30), |s| {
        let screen = without_styles(s);
        let earlier = screen.find("the earlier answer");
        earlier.is_some_and(|at| screen[at..].contains(typed))
    });
    assert!(
        below,
        "{typed:?} never showed below the first frame:\n{}",
        pty.screen()
    );
    let screen = without_styles(&pty.screen());
    let (earlier, line) = (screen.find("the earlier answer"), screen.find(typed));
    assert!(
        earlier < line,
        "the line typed at attach did not wait for the first frame:\n{screen}"
    );
}
