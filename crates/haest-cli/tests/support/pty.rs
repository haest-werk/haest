//! A pseudo-terminal to run the `haest` binary on: the test types into it as
//! a human at the keyboard would, and reads what haest shows.
//!
//! It runs in packet mode, so it also sees each time haest drops what was
//! typed ahead (`tcflush`): a question at the terminal takes only what is
//! typed after that ([`Pty::flushes`]). A test waits for that, for the
//! prompt to open ([`Pty::at_prompt`]) or, in the TUI's pane, for the frame
//! that draws a question to end ([`Pty::drawn`]), instead of sleeping.

use std::{
    ffi::{CStr, OsStr},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The terminal's keyboard and screen. Its other end, for a child's stdin,
/// stdout or stderr, is what [`Pty::open`] returns with it.
pub(crate) struct Pty {
    /// The one descriptor of this end: the screen's reader holds it too.
    keyboard: Arc<File>,
    shown: Arc<Mutex<Vec<u8>>>,
    /// How many times haest dropped what was typed ahead.
    flushed: Arc<AtomicUsize>,
    /// Tells the screen's reader to let go of its end ([`Pty::hang_up`]).
    closing: Arc<AtomicBool>,
    reader: JoinHandle<()>,
}

/// `O_CLOFORK`, from macOS's `<sys/fcntl.h>` (the libc crate lacks it): no
/// fork copies the descriptor, and no `posix_spawn`. Elsewhere there is none.
#[cfg(target_os = "macos")]
const O_CLOFORK: libc::c_int = 0x0800_0000;
#[cfg(not(target_os = "macos"))]
const O_CLOFORK: libc::c_int = 0;

/// `EREDRIVEOPEN`, from xnu's `bsd/sys/errno.h`: an open of a new
/// pseudo-terminal raced another one's close, and the kernel's own ten
/// tries at it ran out (`vn_open_auth`, "the tty allocation race"). It is
/// the kernel's to retry, and leaks out under load: 20 in 113,000 opens
/// from 16 threads. One more open gets a terminal. No other system has it.
const EREDRIVEOPEN: i32 = -6;

/// A new pseudo-terminal's two ends, each close-on-exec from the moment it
/// is open: a child another test starts meanwhile inherits neither, and
/// gets the terminal as its stdio only. openpty(3) cannot say so, and an
/// `FD_CLOEXEC` set after it came too late: such a child held this
/// terminal's keyboard open while it ran, and the terminal never hung up
/// before it ended. The keyboard's end is close-on-fork too: std forks to
/// start a child with a `pre_exec` (every haest under test has one), and a
/// child forked meanwhile held that end until its exec, seconds under load,
/// and the terminal hung up only then.
#[expect(unsafe_code, reason = "std cannot open a pseudo-terminal's first end")]
fn ends() -> (OwnedFd, OwnedFd) {
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC | O_CLOFORK;
    let raced = || io::Error::last_os_error().raw_os_error() == Some(EREDRIVEOPEN);
    let mut master = -1;
    for _ in 0..100 {
        // SAFETY: no memory is passed.
        master = unsafe { libc::posix_openpt(flags) };
        if master >= 0 || !raced() {
            break;
        }
    }
    assert!(master >= 0, "posix_openpt: {}", io::Error::last_os_error());
    // SAFETY: posix_openpt made it, and nothing else owns it.
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    let fd = master.as_raw_fd();
    // SAFETY: a valid descriptor; no memory is passed.
    let granted = unsafe { libc::grantpt(fd) };
    assert_eq!(granted, 0, "grantpt: {}", io::Error::last_os_error());
    // SAFETY: as above.
    let unlocked = unsafe { libc::unlockpt(fd) };
    assert_eq!(unlocked, 0, "unlockpt: {}", io::Error::last_os_error());
    let name = {
        // ptsname(3) names it in a buffer of its own: one test at a time.
        static NAMING: Mutex<()> = Mutex::new(());
        let _one = NAMING.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: a valid descriptor; no memory is passed.
        let name = unsafe { libc::ptsname(fd) };
        assert!(!name.is_null(), "ptsname: {}", io::Error::last_os_error());
        // SAFETY: a NUL-terminated string, copied before the lock is let go.
        OsStr::from_bytes(unsafe { CStr::from_ptr(name) }.to_bytes()).to_owned()
    };
    // std opens it close-on-exec; O_NOCTTY: it never becomes the tests'
    // controlling terminal.
    let slave = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(&name)
        .unwrap_or_else(|e| panic!("{name:?}: {e}"));
    (master, slave.into())
}

impl Pty {
    /// A new terminal (canonical mode, echo on, as a shell leaves it), and
    /// the end a child runs on. Drop that end once the child has it.
    pub(crate) fn open() -> (Self, OwnedFd) {
        Self::answering_with(None)
    }

    /// [`Pty::open`], a terminal that answers a query itself, as one
    /// answers OSC 11 or DA1: the first time it shows `question`, it sends
    /// `answer` back at once (from its reader, not a test's poll).
    pub(crate) fn answering(question: &'static str, answer: &'static str) -> (Self, OwnedFd) {
        Self::answering_with(Some((question, answer)))
    }

    #[expect(
        unsafe_code,
        reason = "std cannot put a pseudo-terminal in packet mode"
    )]
    fn answering_with(mut query: Option<(&'static str, &'static str)>) -> (Self, OwnedFd) {
        let (master, slave) = ends();
        let mut on: libc::c_int = 1;
        // SAFETY: a valid descriptor and a pointer to an int, as TIOCPKT takes.
        let packet = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCPKT, &raw mut on) };
        assert_eq!(packet, 0, "TIOCPKT: {}", io::Error::last_os_error());
        // Shared, never duplicated: std's duplicate is close-on-exec only.
        let keyboard = Arc::new(File::from(master));
        let screen = Arc::clone(&keyboard);
        let shown = Arc::new(Mutex::new(Vec::new()));
        let flushed = Arc::new(AtomicUsize::new(0));
        let closing = Arc::new(AtomicBool::new(false));
        let (sink, flushes, stop) = (shown.clone(), flushed.clone(), closing.clone());
        let reader = std::thread::spawn(move || {
            let mut buf = [0; 4096];
            let mut ready = libc::pollfd {
                fd: screen.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // Ends when every end of the terminal is closed (EIO or 0), or
            // when the test hangs up. In packet mode each read is a status
            // byte: 0, and what was shown after it; else what changed, with
            // no data. A flush does not wake a read that waits (macOS), so
            // the reader looks again every 20 ms. A flush's status is read
            // ahead of what haest showed before it and is still queued (the
            // question it drew), so it counts once nothing is left to read.
            let mut unread = 0;
            while !stop.load(Ordering::Relaxed) {
                let wait = if unread > 0 { 0 } else { 20 };
                // SAFETY: one valid pollfd.
                if unsafe { libc::poll(&raw mut ready, 1, wait) } == 0 {
                    flushes.fetch_add(std::mem::take(&mut unread), Ordering::SeqCst);
                    continue;
                }
                let Ok(n @ 1..) = (&*screen).read(&mut buf) else {
                    break;
                };
                match libc::c_int::from(buf[0]) {
                    libc::TIOCPKT_DATA => {
                        let mut shown = sink.lock().unwrap();
                        shown.extend_from_slice(&buf[1..n]);
                        if let Some((question, answer)) = query
                            && shown
                                .windows(question.len())
                                .any(|w| w == question.as_bytes())
                        {
                            (&*screen).write_all(answer.as_bytes()).unwrap();
                            query = None;
                        }
                    }
                    status if status & libc::TIOCPKT_FLUSHREAD != 0 => unread += 1,
                    _ => {}
                }
            }
            flushes.fetch_add(unread, Ordering::SeqCst);
        });
        let pty = Self {
            keyboard,
            shown,
            flushed,
            closing,
            reader,
        };
        (pty, slave)
    }

    /// Keys typed at the terminal (`\n` is Enter).
    pub(crate) fn type_keys(&mut self, keys: &str) {
        (&*self.keyboard).write_all(keys.as_bytes()).unwrap();
    }

    /// Everything the terminal showed so far.
    pub(crate) fn screen(&self) -> String {
        String::from_utf8_lossy(&self.shown.lock().unwrap()).into_owned()
    }

    /// Every end of the terminal is closed, and all it showed is read: the
    /// screen is whole.
    pub(crate) fn closed(&self) -> bool {
        Arc::strong_count(&self.shown) == 1
    }

    /// How many times haest dropped what was typed ahead at this terminal
    /// so far: a question does once it is drawn, and takes only what is
    /// typed after that. Each counts once what haest showed before it is
    /// on [`Pty::screen`].
    pub(crate) fn flushes(&self) -> usize {
        self.flushed.load(Ordering::SeqCst)
    }

    /// Waits up to `timeout` until haest has dropped what was typed ahead
    /// `n` times in all: the question drawn then takes the next keys.
    pub(crate) fn wait_for_flushes(&self, timeout: Duration, n: usize) -> bool {
        let deadline = Instant::now() + timeout;
        while self.flushes() < n {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    /// Waits up to `timeout` for the line editor's prompt to open past
    /// byte `since` of the screen (it has the terminal once it turns
    /// bracketed paste on, `ESC [?2004h`), then types `keys`. False when no
    /// prompt opened in time.
    pub(crate) fn at_prompt(&mut self, since: usize, timeout: Duration, keys: &str) -> bool {
        let open = self.wait_for(timeout, |s| {
            s.get(since..).is_some_and(|s| s.contains("\x1b[?2004h"))
        });
        if open {
            self.type_keys(keys);
        }
        open
    }

    /// Waits up to `timeout` until the screen shows `text` (its last time)
    /// with the line editor's prompt after it, and the editor has the
    /// terminal: it turns bracketed paste on once it does (`ESC [?2004h`)
    /// and off as it lets go, so a key typed from then on is the editor's.
    /// A line shown while the prompt is open is drawn above it, the prompt
    /// drawn again below. False when it did not in time.
    pub(crate) fn prompt_after(&self, text: &str, timeout: Duration) -> bool {
        self.wait_for(timeout, |s| {
            let on = s.rfind("\x1b[?2004h");
            let editing = on.is_some_and(|on| s.rfind("\x1b[?2004l").is_none_or(|off| on > off));
            editing && s.rfind(text).is_some_and(|at| s[at..].contains('❯'))
        })
    }

    /// Waits up to `timeout` until the TUI's pane has drawn what satisfies
    /// `done` past byte `since`, in frames it finished: the pane ends each
    /// with `ESC [?2026l` (synchronized output off), where a terminal shows
    /// it. A question it draws takes only the keys read after that (PLAN
    /// D79), so a test waits here, not for the question's bytes, before it
    /// types the answer.
    pub(crate) fn drawn(
        &self,
        since: usize,
        timeout: Duration,
        done: impl Fn(&str) -> bool,
    ) -> bool {
        self.wait_for(timeout, |s| {
            s.get(since..)
                .and_then(|s| s.rfind("\x1b[?2026l").map(|end| &s[..end]))
                .is_some_and(&done)
        })
    }

    /// Waits up to `timeout` for the screen to satisfy `done`.
    pub(crate) fn wait_for(&self, timeout: Duration, done: impl Fn(&str) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if done(&self.screen()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        done(&self.screen())
    }

    /// The terminal goes away, as a closed window's does: every end of it
    /// on this side is closed. What it showed until then.
    pub(crate) fn hang_up(self) -> String {
        let Self {
            keyboard,
            shown,
            closing,
            reader,
            ..
        } = self;
        closing.store(true, Ordering::Relaxed);
        reader.join().unwrap();
        drop(keyboard);
        String::from_utf8_lossy(&shown.lock().unwrap()).into_owned()
    }
}

/// The words `screen` shows, in order: the text between its escape
/// sequences, split at whitespace. ratatui draws a pane's row by moving the
/// cursor over a cell the screen already holds (a blank in the default
/// colors) rather than writing it again, so a plain row's words are apart
/// in the bytes though the terminal shows them one space apart.
pub(crate) fn words(screen: &str) -> Vec<&str> {
    screen
        .split('\x1b')
        .map(|part| match part.strip_prefix('[') {
            // A CSI sequence: parameters and intermediates, one final byte.
            Some(csi) => {
                let rest = csi.trim_start_matches(|c: char| ('\x20'..='\x3f').contains(&c));
                rest.get(1..).unwrap_or("")
            }
            None => part,
        })
        .flat_map(str::split_whitespace)
        .collect()
}

/// The terminal `end` reads keys a line at a time and echoes them, as a
/// shell leaves it.
pub(crate) fn keys_cooked(end: &OwnedFd) -> bool {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    #[expect(unsafe_code, reason = "tcgetattr(3): how the terminal reads keys now")]
    // SAFETY: a valid descriptor and room for one termios.
    let read = unsafe { libc::tcgetattr(end.as_raw_fd(), termios.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    #[expect(unsafe_code, reason = "tcgetattr filled it")]
    // SAFETY: tcgetattr succeeded, so every field is set.
    let termios = unsafe { termios.assume_init() };
    let cooked = libc::ICANON | libc::ECHO;
    termios.c_lflag & cooked == cooked
}
