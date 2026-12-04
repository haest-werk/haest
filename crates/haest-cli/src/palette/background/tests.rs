//! The query written on a pseudo-terminal that answers both questions,
//! only DA1, nothing, an answer that never ends, or a flood of keys; when
//! the read stops; and when the query is not written at all.

use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, OwnedFd},
    thread::JoinHandle,
};

use super::*;
use crate::{ask::tests::terminal, palette::tests::vars};

const WHITE: Rgb = (255, 255, 255);

/// Not queried under GNU screen: its own `STY`, or a `TERM` of `screen`
/// outside tmux.
#[test]
fn gnu_screen_is_told_by_sty_or_by_term_outside_tmux() {
    let screen = |env: &[(&str, &str)]| under_screen(vars(env));
    let tmux = ("TMUX", "/tmp/tmux-501/default,1,0");
    assert!(screen(&[("STY", "123.pts-0.host")]));
    assert!(screen(&[("TERM", "screen")]));
    assert!(screen(&[("TERM", "screen.xterm-256color")]));
    assert!(screen(&[("STY", "1.x"), tmux]));
    assert!(!screen(&[]));
    assert!(!screen(&[("TERM", "xterm-256color")]));
    assert!(!screen(&[("TERM", "screen-256color"), tmux]));
    assert!(!screen(&[("TERM", "tmux-256color"), tmux]));
}

/// The keys that signal, typed while the keys were raw, are the signals
/// the terminal would have sent; none where it sends none (no `ISIG`, a
/// key turned off).
#[test]
fn the_keys_that_signal_are_their_signals() {
    let (_keyboard, end) = terminal();
    let mut modes = modes::current(end.as_raw_fd()).unwrap();
    modes.c_lflag |= libc::ISIG;
    modes.c_cc[libc::VINTR] = 0x03;
    modes.c_cc[libc::VQUIT] = 0x1c;
    modes.c_cc[libc::VSUSP] = 0x1a;
    let keys = b"a\x03b\x1a\x1c";
    let sent = [libc::SIGINT, libc::SIGTSTP, libc::SIGQUIT];
    assert_eq!(signals(keys, &modes), sent);
    assert!(signals(b"plain", &modes).is_empty());
    modes.c_cc[libc::VINTR] = libc::_POSIX_VDISABLE;
    assert!(signals(b"\x03", &modes).is_empty());
    modes.c_lflag &= !libc::ISIG;
    assert!(signals(keys, &modes).is_empty());
}

/// A pipe or a socket has come to its end only once what writes it closed
/// it and all it wrote was read: until then a program may still be writing
/// it, from the same terminal.
#[test]
fn a_pipe_is_drained_once_its_writer_is_done_and_it_is_read() {
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    assert!(!drained(reader.as_raw_fd()), "nothing written yet");
    writer.write_all(b"diff").unwrap();
    assert!(!drained(reader.as_raw_fd()), "written");
    drop(writer);
    assert!(!drained(reader.as_raw_fd()), "closed, not read");
    reader.read_to_end(&mut Vec::new()).unwrap();
    assert!(drained(reader.as_raw_fd()), "closed and read");

    let (mut ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    assert!(!drained(ours.as_raw_fd()), "a socket still open");
    drop(theirs);
    ours.read_to_end(&mut Vec::new()).unwrap();
    assert!(drained(ours.as_raw_fd()), "a socket closed and read");
}

/// A terminal on `keyboard`'s side: reads both questions, then sends
/// `answer` (nothing when empty). Its thread gives back what it read, and
/// the keyboard: open until the test lets go of it, as a closed one hangs
/// the terminal up (and macOS drops what it held).
fn answering(keyboard: File, answer: &'static str) -> JoinHandle<(Vec<u8>, File)> {
    answering_in(keyboard, vec![(Duration::ZERO, answer)])
}

/// [`answering`] in `parts`, each sent the time before it after the last.
fn answering_in(
    mut keyboard: File,
    parts: Vec<(Duration, &'static str)>,
) -> JoinHandle<(Vec<u8>, File)> {
    std::thread::spawn(move || {
        let mut queried = Vec::new();
        let mut byte = [0_u8];
        while !queried.ends_with(QUERY) && keyboard.read(&mut byte).unwrap() == 1 {
            queried.push(byte[0]);
        }
        for (pause, part) in parts {
            std::thread::sleep(pause);
            keyboard.write_all(part.as_bytes()).unwrap();
        }
        (queried, keyboard)
    })
}

/// Something arrives at `fd` within `ms` milliseconds.
fn arrives(fd: &impl AsRawFd, ms: u64) -> bool {
    modes::readable(fd.as_raw_fd(), Duration::from_millis(ms)).unwrap()
}

/// What waits to be read at `end` now, its keys raw for the read.
fn waiting_at(end: &OwnedFd) -> Vec<u8> {
    let _raw = modes::Changed::on(end.as_raw_fd(), raw);
    let mut left = Vec::new();
    let mut byte = [0_u8];
    let mut tty = File::from(end.try_clone().unwrap());
    while arrives(end, 200) && tty.read(&mut byte).unwrap() == 1 {
        left.push(byte[0]);
    }
    left
}

/// The terminal's keys cooked and echoed, as a shell leaves them.
fn cooked(end: &OwnedFd) -> bool {
    let modes = modes::current(end.as_raw_fd()).unwrap();
    let cooked = libc::ICANON | libc::ECHO | libc::ISIG;
    modes.c_lflag & cooked == cooked
}

/// A terminal that answers both: its background, as soon as DA1's answer
/// is in, its keys cooked again, and a key typed after the answers left
/// for the prompt.
#[tokio::test]
async fn a_terminal_that_answers_gives_its_background() {
    let (keyboard, end) = terminal();
    let terminal = answering(keyboard, "\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;22cx");
    let started = Instant::now();
    let background = background_of(
        &File::from(end.try_clone().unwrap()),
        Duration::from_secs(20),
    );
    assert_eq!(background, Some(WHITE));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let (queried, _keyboard) = terminal.join().unwrap();
    assert_eq!(queried, QUERY);
    assert!(cooked(&end));
    assert_eq!(waiting_at(&end), b"x");
}

/// A terminal that knows no OSC 11 answers DA1 alone: no background, at
/// once, not at the wait's end.
#[tokio::test]
async fn a_terminal_that_answers_only_da1_costs_one_round_trip() {
    let (keyboard, end) = terminal();
    let terminal = answering(keyboard, "\x1b[?1;2c");
    let started = Instant::now();
    let background = background_of(
        &File::from(end.try_clone().unwrap()),
        Duration::from_secs(20),
    );
    assert_eq!(background, None);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    let _keyboard = terminal.join().unwrap();
    assert!(cooked(&end));
    assert_eq!(waiting_at(&end), b"");
}

/// A terminal that answers nothing holds haest up for the wait, then its
/// keys are cooked again.
#[tokio::test]
async fn a_terminal_that_answers_nothing_holds_up_only_the_wait() {
    let (keyboard, end) = terminal();
    let terminal = answering(keyboard, "");
    let wait = Duration::from_millis(150);
    let started = Instant::now();
    let background = background_of(&File::from(end.try_clone().unwrap()), wait);
    let took = started.elapsed();
    assert_eq!(background, None);
    assert!(took >= wait && took < wait * 20, "{took:?}");
    let _keyboard = terminal.join().unwrap();
    assert!(cooked(&end));
}

/// Keys typed ahead (a line, or keys with no Enter) are not read: the
/// terminal is not queried, and they stay for the prompt.
#[tokio::test]
async fn keys_typed_ahead_stay_and_the_terminal_is_not_queried() {
    for typed in ["ls\n", "fix the"] {
        let (mut keyboard, end) = terminal();
        keyboard.write_all(typed.as_bytes()).unwrap();
        // Its echo, read off: the terminal has the keys before the query.
        let mut echo = [0_u8; 64];
        while arrives(&keyboard, 200) {
            let _ = keyboard.read(&mut echo).unwrap();
        }
        let background = background_of(
            &File::from(end.try_clone().unwrap()),
            Duration::from_secs(20),
        );
        assert_eq!(background, None, "{typed:?}");
        assert!(cooked(&end));
        assert_eq!(waiting_at(&end), typed.as_bytes(), "{typed:?}");
        assert!(
            !arrives(&keyboard, 100),
            "queried with {typed:?} typed ahead"
        );
    }
}

/// The read stops `wait` after the query; an answer's first byte (ESC)
/// moves that to `wait` after it, once: a key or a later ESC moves nothing.
#[test]
fn the_deadline_moves_once_for_an_answer_begun() {
    let asked = Instant::now();
    let wait = Duration::from_secs(1);
    let at = |ms| asked + Duration::from_millis(ms);
    let mut deadline = Deadline::after(asked, wait);
    assert_eq!(deadline.left(asked), wait);
    deadline.came(b'x', at(100));
    assert_eq!(deadline.left(asked), wait, "a key moved it");
    deadline.came(0x1b, at(600));
    assert_eq!(deadline.left(asked), Duration::from_millis(1600));
    deadline.came(0x1b, at(1500));
    assert_eq!(
        deadline.left(asked),
        Duration::from_millis(1600),
        "moved twice"
    );
    assert_eq!(deadline.left(at(2000)), Duration::ZERO);
}

/// On a terminal: an answer begun late that never ends, keys (arrow keys,
/// ESC and all) still coming, holds haest up no longer than its one extra
/// wait.
#[tokio::test]
async fn an_answer_that_never_ends_stops_the_read_all_the_same() {
    let (keyboard, end) = terminal();
    let mut parts = vec![(Duration::from_millis(300), "\x1b[?62")];
    parts.extend([(Duration::from_millis(100), "\x1b[A"); 30]);
    let answers = answering_in(keyboard, parts);
    let started = Instant::now();
    let background = background_of(&File::from(end.try_clone().unwrap()), WAIT);
    let took = started.elapsed();
    assert_eq!(background, None);
    assert!(took >= WAIT && took < WAIT * 3, "{took:?}");
    let _keyboard = answers.join().unwrap();
}

/// A flood (a paste) is read only to [`MOST`] bytes: the read stops there,
/// at once, and the rest stays for the prompt.
#[tokio::test]
async fn a_flood_is_read_to_its_cap_and_the_rest_stays() {
    let (keyboard, end) = terminal();
    let flood: &'static str = "x".repeat(1000).leak();
    let terminal = answering(keyboard, flood);
    let started = Instant::now();
    let background = background_of(&File::from(end.try_clone().unwrap()), WAIT * 20);
    assert_eq!(background, None);
    assert!(started.elapsed() < WAIT * 10, "{:?}", started.elapsed());
    let _keyboard = terminal.join().unwrap();
    assert_eq!(waiting_at(&end).len(), 1000 - MOST);
}
