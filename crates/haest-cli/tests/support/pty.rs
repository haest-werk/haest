//! A pseudo-terminal to run the `haest` binary on: the test types into it as
//! a human at the keyboard would, and reads what haest shows.
//!
//! It runs in packet mode, so it also sees each time haest drops what was
//! typed ahead (`tcflush`): a question at the terminal takes only what is
//! typed after that ([`Pty::flushes`]). A test waits for that, or for the
//! prompt to open ([`Pty::at_prompt`]), instead of sleeping.

use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::null_mut,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The terminal's keyboard and screen. Its other end, for a child's stdin,
/// stdout or stderr, is what [`Pty::open`] returns with it.
pub(crate) struct Pty {
    keyboard: File,
    shown: Arc<Mutex<Vec<u8>>>,
    /// How many times haest dropped what was typed ahead.
    flushed: Arc<AtomicUsize>,
    /// Tells the screen's reader to let go of its end ([`Pty::hang_up`]).
    closing: Arc<AtomicBool>,
    reader: JoinHandle<()>,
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
        reason = "std cannot open a pseudo-terminal or put it in packet mode"
    )]
    fn answering_with(mut query: Option<(&'static str, &'static str)>) -> (Self, OwnedFd) {
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: two valid out-pointers; the name, termios and size may be
        // null (termios and size are `*const` on Linux, `*mut` on macOS).
        let opened = unsafe {
            libc::openpty(
                &raw mut master,
                &raw mut slave,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        assert_eq!(opened, 0, "openpty: {}", std::io::Error::last_os_error());
        // SAFETY: openpty made it, and nothing else owns it.
        let master = unsafe { OwnedFd::from_raw_fd(master) };
        // SAFETY: as above.
        let slave = unsafe { OwnedFd::from_raw_fd(slave) };
        for fd in [&master, &slave] {
            // A child gets the terminal as its stdio only, not these.
            // SAFETY: a valid descriptor; no memory is passed.
            unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        let mut on: libc::c_int = 1;
        // SAFETY: a valid descriptor and a pointer to an int, as TIOCPKT takes.
        let packet = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCPKT, &raw mut on) };
        assert_eq!(packet, 0, "TIOCPKT: {}", std::io::Error::last_os_error());
        let mut screen = File::from(master.try_clone().unwrap());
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
            // the reader looks again every 20 ms.
            while !stop.load(Ordering::Relaxed) {
                // SAFETY: one valid pollfd.
                if unsafe { libc::poll(&raw mut ready, 1, 20) } == 0 {
                    continue;
                }
                let Ok(n @ 1..) = screen.read(&mut buf) else {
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
                            screen.write_all(answer.as_bytes()).unwrap();
                            query = None;
                        }
                    }
                    status if status & libc::TIOCPKT_FLUSHREAD != 0 => {
                        flushes.fetch_add(1, Ordering::SeqCst);
                    }
                    _ => {}
                }
            }
        });
        let keyboard = File::from(master);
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
        self.keyboard.write_all(keys.as_bytes()).unwrap();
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
    /// typed after that.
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

/// `command` starts in a session of its own whose controlling terminal is
/// its stdin (a [`Pty`]'s end): it leads the terminal's foreground process
/// group, as a shell's job in the foreground does, so the keys the terminal
/// turns into signals (Ctrl+C's SIGINT) reach that whole group.
#[expect(unsafe_code, reason = "setsid(2) and TIOCSCTTY between fork and exec")]
pub(crate) fn in_the_foreground(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    let lead = || {
        // SAFETY: setsid(2) takes nothing and is async-signal-safe.
        if unsafe { libc::setsid() } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: ioctl(2) on stdin with an integer argument;
        // async-signal-safe.
        if unsafe { libc::ioctl(0, libc::TIOCSCTTY.into(), 0) } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `lead` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { command.pre_exec(lead) };
}

/// The terminal `end` reads keys a line at a time and echoes them, as a
/// shell leaves it.
pub(crate) fn keys_cooked(end: &OwnedFd) -> bool {
    let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
    #[expect(unsafe_code, reason = "tcgetattr(3): how the terminal reads keys now")]
    // SAFETY: a valid descriptor and room for one termios.
    let read = unsafe { libc::tcgetattr(end.as_raw_fd(), termios.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    #[expect(unsafe_code, reason = "tcgetattr filled it")]
    // SAFETY: tcgetattr succeeded, so every field is set.
    let termios = unsafe { termios.assume_init() };
    let cooked = libc::ICANON | libc::ECHO;
    termios.c_lflag & cooked == cooked
}
