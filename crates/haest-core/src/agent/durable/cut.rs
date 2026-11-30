//! An answer a durable resume went past: the model call was cut (a
//! suspend, a kill, an error), the partial answer landed, and the resumed
//! run asks the model again.

use std::borrow::Cow;

use crate::messages::{Message, StopReason};

/// `history` as the loop sends it: without an answer that failed (stopped
/// [`Aborted`](StopReason::Aborted) or on an [`Error`](StopReason::Error))
/// and that no user message follows. Only a resumed durable run has one:
/// any other turn ends on a failed answer, and the next one starts with a
/// user message. A request ending on it would have the model go on from
/// its partial text. History and the session file keep it.
pub(in crate::agent) fn past_cut_answers(history: &[Message]) -> Cow<'_, [Message]> {
    let cut = |i: usize| {
        matches!(&history[i], Message::Assistant(a)
            if matches!(a.stop_reason, StopReason::Aborted | StopReason::Error))
            && !matches!(history.get(i + 1), Some(Message::User(_)))
    };
    if !(0..history.len()).any(cut) {
        return Cow::Borrowed(history);
    }
    let kept = (history.iter().enumerate()).filter(|&(i, _)| !cut(i));
    Cow::Owned(kept.map(|(_, m)| m.clone()).collect())
}
