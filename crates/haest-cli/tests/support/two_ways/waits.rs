//! What a run waits for on the screen. Each polls for what it waits for;
//! none sleeps a guessed time.

use std::time::{Duration, Instant};

use super::{
    Run, Ui, WAIT,
    screen::{FOOTER, text_of},
};

/// The pane finished a frame (synchronized output off, as
/// [`Pty::drawn`](crate::support::pty::Pty::drawn) reads it).
pub(super) const FRAME_END: &str = "\x1b[?2026l";
/// The pane's status row says this only between turns.
const PANE_IDLE: &str = "Ctrl+J new line";

impl Run {
    /// Waits until the terminal shows what satisfies `done` (in the pane,
    /// in frames it finished), answering the pane's queries meanwhile;
    /// panics after [`WAIT`] with the screen.
    pub(crate) fn until(&mut self, what: &str, done: impl Fn(&str) -> bool) {
        assert!(
            self.settles(WAIT, &done),
            "{:?} {:?}: never {what}:\n{}",
            self.way,
            self.ui,
            self.shown()
        );
    }

    /// Waits up to `within` until the terminal shows what satisfies
    /// `done`: whether it did. For a state one way may never draw, where
    /// the comparison after it says what that way drew instead.
    pub(crate) fn settles(&mut self, within: Duration, done: impl Fn(&str) -> bool) -> bool {
        let deadline = Instant::now() + within;
        loop {
            self.answer_queries();
            let screen = self.pty.screen();
            let drawn = match self.ui {
                Ui::Line => screen.as_str(),
                Ui::Tui => screen.rfind(FRAME_END).map_or("", |end| &screen[..end]),
            };
            if done(&text_of(drawn)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Waits until the terminal shows `text`.
    pub(crate) fn shows(&mut self, text: &str) {
        self.until(&format!("showed {text:?}"), |s| s.contains(text));
    }

    /// Waits until `turns` turns have ended on the screen (each ends with
    /// its footer) and haest waits for the next line.
    pub(crate) fn idle_after(&mut self, turns: usize) {
        let ui = self.ui;
        self.until(&format!("idle after {turns} turns"), |s| {
            s.matches(FOOTER).count() >= turns && idle(ui, s)
        });
    }

    /// Waits until the terminal shows `reply`, the footer of its turn after
    /// it, and haest waits for the next line. Read without whitespace: a
    /// row drawn askew may wrap the reply anywhere.
    pub(crate) fn idle_after_reply(&mut self, reply: &str) {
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
    pub(crate) fn idle_showing(&mut self, text: &str) {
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
}

/// haest waits for the next line: in lines the prompt is the last row; in
/// the pane its status row says what it says between turns.
fn idle(ui: Ui, shown: &str) -> bool {
    let last = shown.lines().last().unwrap_or_default();
    match ui {
        Ui::Line => last == "❯",
        Ui::Tui => last.contains(PANE_IDLE),
    }
}
