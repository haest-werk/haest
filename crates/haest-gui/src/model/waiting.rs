//! How many asks wait, approvals and questions apart: an approval raises
//! the alarm (the warning's color, the approval panel shown), a question
//! that warns of nothing (an ANVIL block's) never does.

use haest::wire::AskKind;

use super::{Ask, AskId, SessionModel};

/// How many asks wait, by what they ask, and how many haest-gui can answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Waiting {
    /// Approvals, and asks of a kind this haest-gui does not know (read as
    /// approvals: [`Ask::alarms`]).
    pub approvals: usize,
    /// A terminal's questions that warn of nothing.
    pub questions: usize,
    /// The approvals haest-gui can answer here
    /// ([`SessionModel::answerable`]): what the panel's keys answer.
    pub answerable: usize,
}

impl Waiting {
    /// What waits in `queue` (an [`approval_queue`](super::approval_queue)).
    pub fn of<'a>(queue: impl IntoIterator<Item = (&'a SessionModel, &'a Ask)>) -> Self {
        queue.into_iter().fold(Self::default(), |mut w, (s, a)| {
            if a.alarms() {
                w.approvals += 1;
            } else {
                w.questions += 1;
            }
            w.answerable += usize::from(s.answerable(a));
            w
        })
    }

    /// What waits, each kind counted ("2 approvals · 1 question"); empty
    /// when nothing does.
    pub fn label(self) -> String {
        [(self.approvals, "approval"), (self.questions, "question")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}{}", if n == 1 { "" } else { "s" }))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// The asks the panel's keys move among and answer, oldest first, by
/// session id and ask: the approvals haest-gui can answer here
/// ([`SessionModel::answerable`]). A card that says to answer it elsewhere
/// is never selected, so Enter never lands where it would do nothing.
pub fn keyed<'a>(
    queue: impl IntoIterator<Item = (&'a SessionModel, &'a Ask)>,
) -> Vec<(String, AskId)> {
    queue
        .into_iter()
        .filter(|(s, a)| s.answerable(a))
        .map(|(s, a)| (s.sid.clone(), a.id))
        .collect()
}

impl Ask {
    /// It asks for an approval, or for something this haest-gui does not
    /// know (which may be one): it raises the alarm. A question that warns
    /// of nothing does not.
    pub fn alarms(&self) -> bool {
        self.kind != AskKind::Question
    }
}

#[cfg(test)]
mod tests {
    use haest::session::Frame;
    use haest::wire::{Access, ApprovalAsk, Envelope, Outbound, Path, Question, WIRE_V};

    use super::*;
    use crate::model::{AskId, Conn, SessionModel, approval_queue};

    fn frame(seq: u64, body: Outbound) -> Frame {
        Envelope {
            v: WIRE_V,
            sid: "s1".into(),
            seq,
            ts: seq,
            path: Path::main(),
            msg: None,
            body: body.into(),
        }
    }

    fn asked(text: &str, kind: AskKind) -> Outbound {
        Outbound::Ask(Question::new(text, kind))
    }

    /// A terminal's question that warns of nothing (an ANVIL block's) waits
    /// apart from the approvals: counted as a question, it raises no alarm.
    /// An approval does, asked by a peer's ask or at a terminal alone.
    #[test]
    fn a_question_waits_apart_from_the_approvals() {
        let mut s = SessionModel::new("s1", Access::Command);
        s.conn = Conn::Live;
        let approval = Outbound::ApprovalAsk(ApprovalAsk::new(1, "Bash", "run make", "make"));
        s.apply(&frame(1, approval));
        s.apply(&frame(2, asked("Deploy where? ", AskKind::Question)));
        s.apply(&frame(3, asked("Allow Bash: make?", AskKind::Permission)));
        let queue = approval_queue([&s]);
        let waiting = Waiting::of(queue.iter().copied());
        assert_eq!((waiting.approvals, waiting.questions), (2, 1));
        let alarms: Vec<_> = queue
            .iter()
            .filter(|(_, a)| a.alarms())
            .map(|(_, a)| a.id)
            .collect();
        assert_eq!(alarms, [AskId::Approval(1), AskId::Terminal(3)]);
    }

    /// Only an approval haest-gui can answer counts as one the panel's keys
    /// answer: not one on a watch socket, nor one a terminal asks alone, nor
    /// one on a lost connection.
    #[test]
    fn only_an_approval_answerable_here_counts_as_answerable() {
        let session = |sid: &str, access| {
            let mut s = SessionModel::new(sid, access);
            s.conn = Conn::Live;
            s
        };
        let approval = || Outbound::ApprovalAsk(ApprovalAsk::new(1, "Bash", "run make", "make"));
        let mut watched = session("w", Access::Watch);
        watched.apply(&frame(1, approval()));
        let mut terminal = session("t", Access::Command);
        terminal.apply(&frame(1, asked("Allow Bash: make?", AskKind::Permission)));
        let mut lost = session("l", Access::Command);
        lost.apply(&frame(1, approval()));
        lost.conn = Conn::Lost("gone".into());
        let none = Waiting::of(approval_queue([&watched, &terminal, &lost]));
        assert_eq!((none.approvals, none.answerable), (3, 0));

        let mut command = session("c", Access::Command);
        command.apply(&frame(1, approval()));
        let one = Waiting::of(approval_queue([&watched, &terminal, &command]));
        assert_eq!((one.approvals, one.answerable), (3, 1));
    }

    /// The panel's keys move among, and answer, only the approvals
    /// haest-gui can answer: Enter never lands on a card that says to answer
    /// it elsewhere, where it would do nothing.
    #[test]
    fn the_keys_move_only_among_the_approvals_answerable_here() {
        let session = |sid: &str, access| {
            let mut s = SessionModel::new(sid, access);
            s.conn = Conn::Live;
            s
        };
        let approval = |n| Outbound::ApprovalAsk(ApprovalAsk::new(n, "Bash", "run make", "make"));
        let mut watched = session("w", Access::Watch);
        watched.apply(&frame(1, approval(1)));
        let mut terminal = session("t", Access::Command);
        terminal.apply(&frame(2, asked("Allow Bash: make?", AskKind::Permission)));
        terminal.apply(&frame(3, asked("Deploy where? ", AskKind::Question)));
        let mut command = session("c", Access::Command);
        command.apply(&frame(4, approval(7)));
        let queue = approval_queue([&watched, &terminal, &command]);
        assert_eq!(queue.len(), 4);
        assert_eq!(keyed(queue), [("c".to_string(), AskId::Approval(7))]);
        assert!(keyed(approval_queue([&watched, &terminal])).is_empty());
    }
}
