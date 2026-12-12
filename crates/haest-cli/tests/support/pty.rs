//! A pseudo-terminal to run the `haest` binary on: the test types into it as
//! a human at the keyboard would, and reads what haest shows.
//!
//! It runs in packet mode, so it also sees each time haest drops what was
//! typed ahead (`tcflush`): a question at the terminal takes only what is
//! typed after that ([`Pty::flushes`]). A test waits for that, for the
//! prompt to open ([`Pty::at_prompt`]) or, in the TUI's pane, for the frame
//! that draws a question to end ([`Pty::drawn`]), instead of sleeping. The
//! one wait by the clock: the pane gives no sign when a question it drew
//! starts taking keys, a fixed time after it showed
//! ([`Pty::answer_in_the_pane`]).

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

// By path: the binary's own tests take this file by path too, where a
// bare `mod` would look beside it.
#[path = "pty/answers.rs"]
mod answers;

pub(crate) use self::answers::Answer;

/// Synchronized output on, then off: what is drawn between them shows at
/// once, as one frame (the pane's, the line editor's).
pub(crate) const FRAME_BEGIN: &str = "\x1b[?2026h";
pub(crate) const FRAME_END: &str = "\x1b[?2026l";

/// The line editor has the terminal: it turned bracketed paste on and
/// started drawing. haest itself keeps bracketed paste on between
/// prompts, so that alone says nothing.
pub(crate) const PROMPT_OPEN: &str = "\x1b[?2004h\x1b[?2026h";

/// How long a question that gives no sign when it takes keys (the TUI's
/// pane, an approval at `haest attach`'s prompt) takes none: haest-cli's
/// `ask::GRACE` (a key read sooner was on its way to what was there
/// before), and a margin for haest to time it from just after the frame
/// the test saw.
pub(crate) const SILENT_GRACE: Duration = Duration::from_millis(400 + 200);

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

/// Packet mode's status byte (`TIOCPKT`): plain data, and the "read queue
/// flushed" bit. The libc crate has them for Apple targets only; xnu's
/// `<sys/ttycom.h>` and Linux's `<asm-generic/ioctls.h>` give both the same
/// values (T162).
const TIOCPKT_DATA: libc::c_int = 0;
const TIOCPKT_FLUSHREAD: libc::c_int = 1;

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
        Self::answering(&[])
    }

    /// [`Pty::open`], a terminal that answers queries itself, as one
    /// answers OSC 11, DA1 or a cursor report: each time it shows a
    /// `question` of `answers`, it sends that one's answer back at once
    /// (from its reader, not a test's poll). Questions are answered in the
    /// order they show, and one inside another is that one's: OSC 11's
    /// query ends with DA1's.
    #[expect(
        unsafe_code,
        reason = "std cannot put a pseudo-terminal in packet mode"
    )]
    pub(crate) fn answering(answers: &[(&'static str, Answer)]) -> (Self, OwnedFd) {
        let answers = answers.to_vec();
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
            // How far `shown` is looked through for questions.
            let mut asked = 0;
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
                    TIOCPKT_DATA => {
                        let mut shown = sink.lock().unwrap();
                        shown.extend_from_slice(&buf[1..n]);
                        asked = answers::answer(&screen, &shown, asked, &answers);
                    }
                    status if status & TIOCPKT_FLUSHREAD != 0 => unread += 1,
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

    /// Everything the terminal showed so far, the bytes as written (a
    /// character may be half there).
    pub(crate) fn bytes(&self) -> Vec<u8> {
        self.shown.lock().unwrap().clone()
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

    /// `text` pasted as a terminal pastes it: between `ESC [200~` and
    /// `ESC [201~` while the program has bracketed paste on (its last
    /// `ESC [?2004` was an `h`), bare otherwise.
    pub(crate) fn paste(&mut self, text: &str) {
        let screen = self.screen();
        let on = screen
            .rfind("\x1b[?2004")
            .is_some_and(|at| screen[at..].starts_with("\x1b[?2004h"));
        let text = if on {
            format!("\x1b[200~{text}\x1b[201~")
        } else {
            text.to_owned()
        };
        self.type_keys(&text);
    }

    /// Waits up to `timeout` for the line editor's prompt to open past
    /// byte `since` of the screen ([`PROMPT_OPEN`]), then types `keys`.
    /// False when no prompt opened in time.
    pub(crate) fn at_prompt(&mut self, since: usize, timeout: Duration, keys: &str) -> bool {
        let open = self.wait_for(timeout, |s| {
            s.get(since..).is_some_and(|s| s.contains(PROMPT_OPEN))
        });
        if open {
            self.type_keys(keys);
        }
        open
    }

    /// Waits up to `timeout` until the screen shows `text` (its last time)
    /// with the prompt after it, and the prompt has the terminal, so a key
    /// typed from then on is the prompt's. Something must have turned
    /// bracketed paste on: the line editor as it opens a prompt
    /// ([`PROMPT_OPEN`]), or the TUI's pane as it comes up (its own
    /// `ESC [?2004h`, with a query between it and its first frame), which
    /// keeps it on while it is up. The line editor turns it off as it lets
    /// go (`ESC [?2004l`, haest then puts it back on between prompts), so
    /// after any such off only the editor's [`PROMPT_OPEN`] counts. A line
    /// shown while the prompt is open is drawn above it, the prompt drawn
    /// again below. False when it did not in time.
    pub(crate) fn prompt_after(&self, text: &str, timeout: Duration) -> bool {
        self.wait_for(timeout, |s| {
            let editing = match s.rfind("\x1b[?2004l") {
                None => s.contains("\x1b[?2004h"),
                Some(off) => s.rfind(PROMPT_OPEN).is_some_and(|on| on > off),
            };
            editing && s.rfind(text).is_some_and(|at| s[at..].contains('❯'))
        })
    }

    /// Waits up to `timeout` until the TUI's pane has drawn what satisfies
    /// `done` past byte `since`, in frames it finished: the pane ends each
    /// with [`FRAME_END`], where a terminal shows it. A question it draws
    /// takes only the keys read after that (PLAN D79), so a test waits
    /// here, not for the question's bytes, before it types the answer.
    pub(crate) fn drawn(
        &self,
        since: usize,
        timeout: Duration,
        done: impl Fn(&str) -> bool,
    ) -> bool {
        self.wait_for(timeout, |s| {
            s.get(since..)
                .and_then(|s| s.rfind(FRAME_END).map(|end| &s[..end]))
                .is_some_and(&done)
        })
    }

    /// `keys` typed to the question just shown, once it takes them:
    /// [`SILENT_GRACE`] on. A line question says when by dropping what was
    /// typed ([`Pty::flushes`]); the pane and `haest attach` say nothing.
    pub(crate) fn answer_once_read(&mut self, keys: &str) {
        std::thread::sleep(SILENT_GRACE);
        self.type_keys(keys);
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

/// A terminal of `cols` by `rows`, as a window's is (a bare one has no size).
pub(crate) fn sized(cols: u16, rows: u16) -> (Pty, OwnedFd) {
    sized_answering(cols, rows, &[])
}

/// [`sized`], a terminal that answers as [`Pty::answering`] says.
pub(crate) fn sized_answering(
    cols: u16,
    rows: u16,
    answers: &[(&'static str, Answer)],
) -> (Pty, OwnedFd) {
    let (pty, end) = Pty::answering(answers);
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    #[expect(unsafe_code, reason = "ioctl(2) TIOCSWINSZ: the terminal's size")]
    // SAFETY: a valid descriptor, and a winsize that outlives the call.
    let set = unsafe { libc::ioctl(end.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) };
    assert_eq!(set, 0, "{}", io::Error::last_os_error());
    (pty, end)
}

/// Where `what` first is in `bytes`.
pub(crate) fn find(bytes: &[u8], what: &str) -> Option<usize> {
    bytes.windows(what.len()).position(|w| w == what.as_bytes())
}

/// Where `what` last is in `bytes`.
pub(crate) fn rfind(bytes: &[u8], what: &str) -> Option<usize> {
    bytes
        .windows(what.len())
        .rposition(|w| w == what.as_bytes())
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
    let cooked = libc::ICANON | libc::ECHO;
    modes(end).c_lflag & cooked == cooked
}

/// The modes of the terminal `end` is open on now.
pub(crate) fn modes(end: &OwnedFd) -> libc::termios {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    #[expect(unsafe_code, reason = "tcgetattr(3): the terminal's modes now")]
    // SAFETY: a valid descriptor and room for one termios.
    let read = unsafe { libc::tcgetattr(end.as_raw_fd(), termios.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", io::Error::last_os_error());
    #[expect(unsafe_code, reason = "tcgetattr filled it")]
    // SAFETY: tcgetattr succeeded, so every field is set.
    unsafe {
        termios.assume_init()
    }
}
