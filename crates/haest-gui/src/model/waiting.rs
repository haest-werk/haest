//! How many asks wait, approvals and questions apart: an approval raises
//! the alarm (the warning's color, the approval panel shown), a question
//! that warns of nothing (an ANVIL block's) never does.

use haest::wire::AskKind;

use super::Ask;

/// How many asks wait, by what they ask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Waiting {
    /// Approvals, and asks of a kind this haest-gui does not know (read as
    /// approvals: [`Ask::alarms`]).
    pub approvals: usize,
    /// A terminal's questions that warn of nothing.
    pub questions: usize,
}

impl Waiting {
    /// What waits among `asks`.
    pub fn of<'a>(asks: impl IntoIterator<Item = &'a Ask>) -> Self {
        asks.into_iter().fold(Self::default(), |mut w, a| {
            if a.alarms() {
                w.approvals += 1;
            } else {
                w.questions += 1;
            }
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
    use haest::wire::{Access, Envelope, Outbound, Path, Question, WIRE_V};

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
        s.apply(&frame(
            1,
            Outbound::ApprovalAsk {
                ask: 1,
                tool_name: "Bash".into(),
                tool_call_id: None,
                description: "run make".into(),
                preview: "make".into(),
                key: None,
            },
        ));
        s.apply(&frame(2, asked("Deploy where? ", AskKind::Question)));
        s.apply(&frame(3, asked("Allow Bash: make?", AskKind::Permission)));
        let queue = approval_queue([&s]);
        let waiting = Waiting::of(queue.iter().map(|(_, a)| *a));
        assert_eq!((waiting.approvals, waiting.questions), (2, 1));
        let alarms: Vec<_> = queue
            .iter()
            .filter(|(_, a)| a.alarms())
            .map(|(_, a)| a.id)
            .collect();
        assert_eq!(alarms, [AskId::Approval(1), AskId::Terminal(3)]);
    }
}
