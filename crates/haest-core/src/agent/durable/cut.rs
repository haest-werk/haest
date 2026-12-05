//! An answer a durable resume went past: the model call was cut (a
//! suspend, a kill, an error), the partial answer landed, and the resumed
//! run asks the model again.

use std::borrow::Cow;

use crate::messages::{Message, StopReason};

/// `history` as the loop sends it: without an answer that failed (stopped
/// [`Aborted`](StopReason::Aborted) or on an [`Error`](StopReason::Error))
/// and that no user message or tool result follows. Only a resumed durable
/// run has one: any other turn ends on a failed answer, and the next one
/// starts with a user message. A request ending on it would have the model
/// go on from its partial text. History and the session file keep it.
///
/// A failed answer this haest wrote has no tool calls (the loop drops them),
/// so a result after one answers a call in it: a stop reason a newer haest
/// added reads as `Error`. Such an answer is sent, or its results would
/// answer no call and the provider would refuse the request.
pub(in crate::agent) fn past_cut_answers(history: &[Message]) -> Cow<'_, [Message]> {
    let cut = |i: usize| {
        matches!(&history[i], Message::Assistant(a)
            if matches!(a.stop_reason, StopReason::Aborted | StopReason::Error))
            && !matches!(
                history.get(i + 1),
                Some(Message::User(_) | Message::Tool(_))
            )
    };
    if !(0..history.len()).any(cut) {
        return Cow::Borrowed(history);
    }
    let kept = (history.iter().enumerate()).filter(|&(i, _)| !cut(i));
    Cow::Owned(kept.map(|(_, m)| m.clone()).collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        agent::test_support::{Opts, agent_with, echo, roles},
        events::LoopEvent,
        messages::{Message, StopReason, ToolResultMessage},
        testing::{ScriptedProvider, text_answer},
    };

    /// An answer a newer haest wrote with a stop reason this haest does not
    /// know reads as `Error`. The results of its calls after it say it was
    /// answered, not cut: the next request carries it, or those results
    /// would answer no call, and the provider would refuse the request.
    #[tokio::test]
    async fn an_answer_its_results_follow_is_sent_whatever_its_stop_reason() {
        let mut answer =
            serde_json::to_value(Message::Assistant(echo("c1", json!({"v": 1})))).unwrap();
        answer["stopReason"] = "paused".into();
        let answer: Message = serde_json::from_value(answer).unwrap();
        assert!(
            matches!(&answer, Message::Assistant(a) if a.stop_reason == StopReason::Error),
            "{answer:?}"
        );
        let result = Message::Tool(ToolResultMessage {
            tool_call_id: "c1".into(),
            tool_name: "Echo".into(),
            content: "echo:1".into(),
            is_error: false,
            media: Vec::new(),
        });
        let history = vec![Message::user("go"), answer.clone(), result.clone()];
        let p = ScriptedProvider::new([text_answer("done")]);
        let (mut agent, _) = agent_with(
            &p,
            Opts {
                history,
                ..Default::default()
            },
        );
        let _ = agent.run("and now?", &mut Vec::<LoopEvent>::new()).await;
        let sent = &p.requests()[0].messages;
        assert_eq!(roles(sent), ["user", "assistant", "tool", "user"]);
        assert_eq!((&sent[1], &sent[2]), (&answer, &result));
    }
}
