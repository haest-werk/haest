//! The REPL's ends of what the pane hands over at once while a turn runs
//! (T68): the lines typed, the interrupts behind them, and the way back
//! into the composer for a line the conversation gives back unread.

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use super::{
    app::{AtOnce, Request},
    drive,
};

/// The lines typed in the pane while no read waits, as they are typed
/// ([`Tui::steered`](super::Tui::steered)), and the way back into the
/// composer for one the conversation gives back unread.
pub(crate) struct Steered {
    pub(super) lines: UnboundedReceiver<AtOnce>,
    pub(super) back: GiveBack,
}

impl Steered {
    /// The next line typed; None once the pane is gone. While lines go at
    /// once, every interrupt in the pane (Ctrl+C, Esc, a hang-up while
    /// something runs) comes this way, and is raised here as the
    /// terminal's SIGINT when the line after it is asked for: the caller
    /// sends each line before it asks for the next, so the conversation
    /// holds every line typed before the interrupt when the interrupt
    /// reaches it. Two interrupts queued back to back are raised with
    /// nothing between them, and tokio's signal stream may hear them as
    /// one: the turn stops, but haest does not quit; a third Ctrl+C quits.
    /// Cancel-safe.
    pub(crate) async fn recv(&mut self) -> Option<String> {
        next_line(&mut self.lines, drive::interrupt).await
    }

    /// Where a line given back goes.
    pub(crate) fn back(&self) -> GiveBack {
        self.back.clone()
    }
}

/// The next line from `lines`, `interrupt` run for each interrupt met on
/// the way to it.
async fn next_line(
    lines: &mut UnboundedReceiver<AtOnce>,
    mut interrupt: impl FnMut(),
) -> Option<String> {
    loop {
        match lines.recv().await? {
            AtOnce::Line(line) => return Some(line),
            AtOnce::Interrupt => interrupt(),
        }
    }
}

/// Text given back unread into the composer
/// ([`Tui::give_back`](super::Tui::give_back)), from any task; nothing
/// once the pane is gone.
#[derive(Clone)]
pub(crate) struct GiveBack(pub(super) Option<UnboundedSender<Request>>);

impl GiveBack {
    /// `text`, sent as the `sent`th turn, into the composer, among the
    /// texts given back before it in the order sent.
    pub(crate) fn give_back(&self, sent: u64, text: &str) {
        if let Some(requests) = &self.0 {
            let text = text.to_owned();
            let _ = requests.send(Request::GiveBack { sent, text });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use tokio::sync::mpsc;

    use super::*;

    /// An interrupt is raised only once every line handed over before it
    /// went to the session: when the line after them is asked for, never
    /// ahead of one, so the conversation holds each line when it stops.
    #[tokio::test]
    async fn an_interrupt_is_raised_after_every_line_before_it_was_sent() {
        let (tx, mut lines) = mpsc::unbounded_channel();
        let handed = [
            AtOnce::Line("a".into()),
            AtOnce::Line("b".into()),
            AtOnce::Interrupt,
            AtOnce::Line("c".into()),
            AtOnce::Interrupt,
        ];
        for at_once in handed {
            tx.send(at_once).unwrap();
        }
        drop(tx);
        let done = RefCell::new(Vec::new());
        let raise = || done.borrow_mut().push("interrupt".to_owned());
        // As the REPL does: each line goes to the session before the next
        // is asked for.
        while let Some(line) = next_line(&mut lines, raise).await {
            done.borrow_mut().push(line);
        }
        assert_eq!(done.into_inner(), ["a", "b", "interrupt", "c", "interrupt"]);
    }
}
