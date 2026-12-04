//! What the renderer hands the pane while it is on the screen: every line
//! it would have written, the answer as it streams, the terminal's own
//! question, and the status row each time a frame changes it. One channel,
//! so the pane takes them in the order the renderer made them.

use haest::session::Frame;
use tokio::sync::{mpsc, oneshot};

use super::status::StatusRow;
use crate::render::{Block, Tone, TurnStatus};

/// One thing the renderer hands the pane.
pub(crate) enum Handoff {
    /// A line of the transcript in its tone (a notice may hold several rows).
    Line(Tone, String),
    /// A tool call's block: its rows go into the transcript, and its
    /// whole, when the rows cut some, is what Ctrl+O shows from now on.
    Block(Block),
    /// A piece of the answer's text as it streams.
    Answer(String),
    /// The answer's text so far is whole (a thought, a tool call or the
    /// turn's end comes next): all of it goes into the transcript first.
    AnswerEnd,
    /// The terminal's own question, answered in the pane; `hidden`: what is
    /// typed to it never shows (an ANVIL `secret`), from its first draw on.
    Ask { question: String, hidden: bool },
    /// Where the answer to the question goes once the human gives it.
    Reply(oneshot::Sender<Option<String>>),
    /// The question was answered, or given up (a peer answered first).
    AskOver,
    /// The status row, changed.
    Status(StatusRow),
    /// haest exits now (the second Ctrl+C): the pane takes what came
    /// before this, puts what it holds of the answer into the transcript,
    /// leaves the screen, and says so here.
    Leave(std::sync::mpsc::SyncSender<()>),
}

/// The renderer's way to the pane.
pub(crate) struct PaneHandle {
    handoffs: mpsc::UnboundedSender<Handoff>,
    status: StatusRow,
}

impl PaneHandle {
    pub(super) fn new(handoffs: mpsc::UnboundedSender<Handoff>) -> Self {
        Self {
            handoffs,
            status: StatusRow::default(),
        }
    }

    fn send(&self, handoff: Handoff) {
        // A pane that left hands its channel back, and what it never took is
        // written as lines ([`super::Tui::finish`]). A send fails only when
        // the pane's task dropped the channel: it panicked or was aborted,
        // and what was sent is lost with it.
        let _ = self.handoffs.send(handoff);
    }

    pub(crate) fn line(&self, tone: Tone, line: String) {
        self.send(Handoff::Line(tone, line));
    }

    pub(crate) fn block(&self, block: Block) {
        self.send(Handoff::Block(block));
    }

    pub(crate) fn answer(&self, text: &str) {
        self.send(Handoff::Answer(text.to_owned()));
    }

    pub(crate) fn answer_end(&self) {
        self.send(Handoff::AnswerEnd);
    }

    pub(crate) fn ask(&self, question: &str, hidden: bool) {
        self.send(Handoff::Ask {
            question: question.to_owned(),
            hidden,
        });
    }

    pub(crate) fn ask_over(&self) {
        self.send(Handoff::AskOver);
    }

    /// The human's answer to the question in the pane: a line as the line
    /// prompt reads it (`y\n`), None when they gave none (Ctrl+D) or the
    /// pane is gone. Dropping it withdraws the wait.
    pub(crate) fn reply(&self) -> oneshot::Receiver<Option<String>> {
        let (to, rx) = oneshot::channel();
        self.send(Handoff::Reply(to));
        rx
    }

    /// haest exits now: what says once the pane has left
    /// ([`Handoff::Leave`]);
    /// it never says so when the pane is gone already.
    pub(crate) fn leave(&self) -> std::sync::mpsc::Receiver<()> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        self.send(Handoff::Leave(tx));
        rx
    }

    /// A frame of the stream came, after which the renderer says the turn
    /// is `turn`: the status row follows it.
    pub(crate) fn frame(&mut self, frame: &Frame, turn: &TurnStatus) {
        if self.status.on(frame, turn) {
            self.send(Handoff::Status(self.status.clone()));
        }
    }
}
