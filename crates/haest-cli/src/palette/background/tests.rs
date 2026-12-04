//! The answers read, and the query written on a pseudo-terminal that
//! answers both, only DA1, or nothing.

use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, OwnedFd},
    thread::JoinHandle,
};

use super::*;
use crate::{ask::tests::terminal, palette::tests::vars};

const WHITE: Rgb = (255, 255, 255);

/// DA1's answer, as xterm gives it.
const DA1: &str = "\x1b[?62;22c";

fn scanned(read: &str) -> Answer {
    scan(read.as_bytes())
}

/// The answer to OSC 11 ends with ST, BEL (macOS Terminal) or the next
/// answer's ESC (rxvt-unicode 9.31); DA1's ends the exchange.
#[test]
fn the_background_is_read_however_its_answer_ends() {
    for end in ["\x1b\\", "\x07", ""] {
        let answer = scanned(&format!("\x1b]11;rgb:ffff/ffff/ffff{end}{DA1}"));
        let want = Answer {
            background: Some(WHITE),
            answered: true,
            keys: Vec::new(),
        };
        assert_eq!(answer, want, "ended by {end:?}");
    }
}

/// A channel is 1 to 4 hex digits, in any case, scaled to 8 bits;
/// rxvt-unicode's `rgba:` has an alpha, not used.
#[test]
fn every_width_of_channel_is_scaled_to_8_bits() {
    let color = |spec: &str| color(spec.as_bytes());
    assert_eq!(color("rgb:f/f/f"), Some(WHITE));
    assert_eq!(color("rgb:0/8/f"), Some((0, 136, 255)));
    assert_eq!(color("rgb:fd/f6/e3"), Some((0xfd, 0xf6, 0xe3)));
    assert_eq!(color("rgb:800/800/800"), Some((128, 128, 128)));
    assert_eq!(color("rgb:FDFD/F6F6/E3E3"), Some((0xfd, 0xf6, 0xe3)));
    assert_eq!(color("rgb:0000/2b2b/3636"), Some((0, 0x2b, 0x36)));
    assert_eq!(color("rgba:ffff/ffff/ffff/c000"), Some(WHITE));
}

/// Anything but three channels of 1 to 4 hex digits (four for `rgba:`)
/// is no color.
#[test]
fn a_color_that_is_not_one_is_none() {
    for junk in [
        "",
        "rgb:",
        "rgb:ff/ff",
        "rgb:ff/ff/ff/ff",
        "rgba:ff/ff/ff",
        "rgb:fffff/0/0",
        "rgb://0",
        "rgb:zz/00/00",
        "rgb:+f/0/0",
        "rgb: f/0/0",
        "#ffffff",
        "white",
        "rgb:ff/ff/ff\u{e9}",
    ] {
        assert_eq!(color(junk.as_bytes()), None, "{junk:?}");
    }
    let answer = scanned(&format!("\x1b]11;rgb:zz/0/0\x07{DA1}"));
    assert_eq!((answer.background, answer.answered), (None, true));
}

/// Only DA1 answered: no background, and the exchange is over.
#[test]
fn da1_alone_is_no_background_and_the_end() {
    for da1 in [DA1, "\x1b[?1;2c", "\x1b[?6c", "\x1b[?c"] {
        let answer = scanned(da1);
        assert_eq!(
            (answer.background, answer.answered),
            (None, true),
            "{da1:?}"
        );
        assert!(answer.keys.is_empty());
    }
}

/// Keys typed around the answers are kept apart from them, an arrow key's
/// escape too; the answer to OSC 10 (the foreground) is not the
/// background.
#[test]
fn keys_around_the_answers_are_keys() {
    let answer = scanned(&format!(
        "a\x03\x1b]10;rgb:0/0/0\x07\x1b[A\x1b]11;rgb:ffff/ffff/ffff\x1b\\b{DA1}"
    ));
    assert_eq!(answer.background, Some(WHITE));
    assert!(answer.answered);
    assert_eq!(answer.keys, b"a\x03\x1b[Ab");
}

/// Cut off before DA1's answer ends, nothing is answered yet, and an
/// answer to OSC 11 not yet ended is no background: a lone ESC may still
/// be ST's first byte.
#[test]
fn a_cut_off_answer_is_not_answered_yet() {
    for cut in [
        "",
        "\x1b",
        "\x1b]11;rgb:ffff/ff",
        "\x1b]11;rgb:ffff/ffff/ffff\x1b",
        "\x1b[?62;2",
        "\x1b[?",
    ] {
        let answer = scanned(cut);
        assert!(!answer.answered, "{cut:?}");
        assert_eq!(answer.background, None, "{cut:?}");
    }
    for cut in [
        "\x1b]11;rgb:ffff/ffff/ffff\x07",
        "\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;2",
    ] {
        let answer = scanned(cut);
        assert_eq!((answer.background, answer.answered), (Some(WHITE), false));
    }
}

/// Not queried under GNU screen (its own `STY`, or a `TERM` of `screen`
/// outside tmux); waited for a second over SSH, else 100 ms.
#[test]
fn how_long_the_answers_are_waited_for() {
    let wait_with = |env: &[(&str, &str)]| wait(vars(env));
    assert_eq!(wait_with(&[("TERM", "xterm-256color")]), Some(WAIT));
    assert_eq!(wait_with(&[]), Some(WAIT));
    let ssh = ("SSH_CONNECTION", "10.0.0.1 50000 10.0.0.2 22");
    assert_eq!(wait_with(&[ssh]), Some(WAIT_SSH));
    assert_eq!(wait_with(&[("SSH_TTY", "/dev/pts/3")]), Some(WAIT_SSH));
    assert_eq!(wait_with(&[("STY", "123.pts-0.host")]), None);
    assert_eq!(wait_with(&[("TERM", "screen")]), None);
    assert_eq!(wait_with(&[("TERM", "screen.xterm-256color")]), None);
    assert_eq!(wait_with(&[("TERM", "screen-256color"), ssh]), None);
    let tmux = ("TMUX", "/tmp/tmux-501/default,1,0");
    assert_eq!(wait_with(&[("TERM", "screen-256color"), tmux]), Some(WAIT));
    assert_eq!(wait_with(&[("TERM", "tmux-256color"), tmux]), Some(WAIT));
    assert_eq!(wait_with(&[("STY", "1.x"), tmux]), None);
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
fn answering(mut keyboard: File, answer: &'static str) -> JoinHandle<(Vec<u8>, File)> {
    std::thread::spawn(move || {
        let mut queried = Vec::new();
        let mut byte = [0_u8];
        while !queried.ends_with(QUERY) && keyboard.read(&mut byte).unwrap() == 1 {
            queried.push(byte[0]);
        }
        keyboard.write_all(answer.as_bytes()).unwrap();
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
