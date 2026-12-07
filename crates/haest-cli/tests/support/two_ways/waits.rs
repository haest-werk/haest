//! What a run waits for on the screen. Each polls for what it waits for,
//! on what the terminal shows ([`Run::shown`]); none sleeps a guessed time.

use std::time::{Duration, Instant};

use super::{
    Run, Ui, WAIT, Way,
    screen::{FOOTER, Screen, diff::assert_same},
};

/// The pane's status row says this only between turns.
const PANE_IDLE: &str = "Ctrl+J new line";

/// `haest attach`'s first frame ends with the line that starts so.
const ATTACHED: &str = "Attached to ";

impl Run {
    /// Waits until the terminal shows what satisfies `done`; panics after
    /// [`WAIT`] with the screen.
    pub(crate) fn until(&self, what: &str, done: impl Fn(&str) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            let shown = self.shown();
            if done(&shown) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{:?} {:?}: never {what}:\n{shown}",
                self.way,
                self.ui
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Waits until the terminal shows `text`.
    pub(crate) fn shows(&self, text: &str) {
        self.until(&format!("showed {text:?}"), |s| s.contains(text));
    }

    /// Waits until haest waits for the next line.
    pub(crate) fn idle(&self) {
        let ui = self.ui;
        self.until("idle", |s| idle(ui, s));
    }

    /// Waits until the terminal has drawn its first frame and waits for
    /// keys, as a person waits before typing: one process, idle at its
    /// prompt; attached, also the line that says it attached, which ends
    /// the first frame (T24). Attach opens its prompt before that frame,
    /// so keys typed sooner land above the conversation it draws.
    pub(crate) fn ready(&self) {
        self.idle();
        if self.way == Way::Attached {
            self.shows(ATTACHED);
        }
    }

    /// Waits until `turns` turns have ended on the screen (each ends with
    /// its footer) and haest waits for the next line.
    pub(crate) fn idle_after(&self, turns: usize) {
        let ui = self.ui;
        self.until(&format!("idle after {turns} turns"), |s| {
            s.matches(FOOTER).count() >= turns && idle(ui, s)
        });
    }

    /// Waits until the terminal shows `reply`, the footer of its turn after
    /// it, and haest waits for the next line. Read without whitespace: a
    /// row drawn askew may wrap the reply anywhere.
    pub(crate) fn idle_after_reply(&self, reply: &str) {
        let ui = self.ui;
        let squeezed = |s: &str| s.split_whitespace().collect::<String>();
        let (reply, footer) = (squeezed(reply), squeezed(FOOTER));
        self.until(&format!("idle after {reply:?}"), |s| {
            squeezed(s)
                .rsplit_once(&reply)
                .is_some_and(|(_, after)| after.contains(&footer))
                && idle(ui, s)
        });
    }

    /// Waits until the terminal shows `text` and haest waits for the next
    /// line.
    pub(crate) fn idle_showing(&self, text: &str) {
        let ui = self.ui;
        self.until(&format!("idle showing {text:?}"), |s| {
            s.contains(text) && idle(ui, s)
        });
    }

    /// Waits until the process at the terminal has exited and all it wrote
    /// is read.
    pub(crate) fn exited(&mut self) {
        assert!(
            self.child.exits(WAIT),
            "{:?} {:?}: still runs:\n{}",
            self.way,
            self.ui,
            self.shown()
        );
        let pty = &self.pty;
        assert!(pty.wait_for(WAIT, |_| pty.closed()), "{}", self.shown());
    }

    /// Waits until this run's screen, [`Run::steady`] and `cut`, is
    /// `reference` (one process's), cell by cell and cursor: what the
    /// comparison tests, so a frame still to come is waited for. After
    /// [`WAIT`], fails with where the two differ.
    pub(crate) fn comes_to(&self, reference: &Screen, cut: impl Fn(Screen) -> Screen) {
        let deadline = Instant::now() + WAIT;
        loop {
            let now = cut(self.steady());
            if now == *reference || Instant::now() >= deadline {
                assert_same(reference, &now);
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// haest waits for the next line: in lines the prompt is the last row; in
/// the pane its status row says what it says between turns.
fn idle(ui: Ui, shown: &str) -> bool {
    let last = shown.lines().last().unwrap_or_default();
    match ui {
        Ui::Line => last.trim_end() == "❯",
        Ui::Tui => last.contains(PANE_IDLE),
    }
}
