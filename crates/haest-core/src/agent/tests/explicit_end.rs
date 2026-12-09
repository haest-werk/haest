//! The explicit end protocol as seen by the next request, the host, and history.

use std::sync::Mutex;

use super::*;
use crate::{
    END_TURN, EndTurnStatus, ToolError, messages::AssistantMessage, threshold::Thresholds,
    tool::ToolOutput, wind_down::WindDown,
};

mod hooks;
mod steering;

fn end_call(id: &str, status: EndTurnStatus) -> AssistantMessage {
    tool_answer(&[(id, "EndTurn", json!({"status": status}))])
}

fn with_policy(p: &ScriptedProvider, enabled: bool) -> Agent {
    let end_tool = FnTool::arc("EndTurn", true, |input, _| async move {
        let status = input["status"]
            .as_str()
            .ok_or_else(|| ToolError::Input("EndTurn takes a status".into()))?
            .parse::<EndTurnStatus>()
            .map_err(|error| ToolError::Input(error.to_string()))?;
        Ok(ToolOutput::text(status.as_str()))
    });
    let read_tool = FnTool::arc("Read", true, |_, _| async {
        Ok(ToolOutput::text("file text"))
    });
    agent_with(
        p,
        Opts {
            explicit_end_turn: enabled,
            tools: Some(vec![end_tool, read_tool]),
            ..Default::default()
        },
    )
    .0
}

#[tokio::test]
async fn a_mixed_end_turn_is_rejected_and_results_reach_the_next_request_in_call_order() {
    for reverse in [false, true] {
        let mut calls = [
            ("read", "Read", json!({})),
            ("mixed", "EndTurn", json!({"status": "blocked"})),
        ];
        if reverse {
            calls.reverse();
        }
        let p = ScriptedProvider::new([
            tool_answer(&calls),
            end_call("end", EndTurnStatus::Complete),
        ]);
        let mut agent = with_policy(&p, true);
        let end = agent.run("go", &mut Vec::new()).await;

        assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
        let requests = p.requests();
        assert_eq!(requests.len(), 2);
        let sent = &requests[1].messages;
        assert_eq!(roles(sent), ["user", "assistant", "tool", "tool"]);
        for (message, (id, _, _)) in sent[2..].iter().zip(calls) {
            assert!(matches!(message, Message::Tool(result)
                if result.tool_call_id == id && result.is_error == (id == "mixed")));
            if id == "read" {
                assert!(matches!(message, Message::Tool(result) if result.content == "file text"));
            }
        }
    }
}

#[tokio::test]
async fn two_text_only_answers_bounce_before_a_third_ends_flagged() {
    let p = ScriptedProvider::new([text_answer("one"), text_answer("two"), text_answer("three")]);
    let mut agent = with_policy(&p, true);
    let host = Arc::new(Asking::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let mut events = Vec::new();
    let end = agent.run("go", &mut events).await;

    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(end.ended_without_end_turn);
    let requests = p.requests();
    assert_eq!(requests.len(), 3);
    let sent = &requests[2].messages;
    assert_eq!(
        roles(sent),
        ["user", "assistant", "user", "assistant", "user"]
    );
    assert!(
        matches!((&sent[2], &sent[4]), (Message::User(a), Message::User(b))
        if a.content == b.content && a.content.contains("EndTurn"))
    );
    assert_eq!(count(&events, |e| matches!(e, LoopEvent::User { .. })), 1);
    assert!(
        host.seen
            .lock()
            .unwrap()
            .iter()
            .take(3)
            .all(|a| matches!(a, Asked::Answer { .. }))
    );
    assert!(matches!(
        agent.history().last(),
        Some(Message::Assistant(_))
    ));
}

#[tokio::test]
async fn a_bad_end_turn_is_an_error_the_model_reads_and_the_turn_continues() {
    let p = ScriptedProvider::new([
        tool_answer(&[("bad", "EndTurn", json!({"status": "invalid"}))]),
        end_call("end", EndTurnStatus::Complete),
    ]);
    let mut agent = with_policy(&p, true);

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    assert_eq!(p.requests().len(), 2);
    let sent = &p.requests()[1].messages;
    assert!(matches!(sent.last(), Some(Message::Tool(r))
        if r.tool_call_id == "bad" && r.is_error && r.content.contains("invalid")));
}

#[tokio::test]
async fn an_aborted_answer_never_gets_a_retry_nudge() {
    let p = ScriptedProvider::new([text_answer("interrupted")]);
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| {
        d.with_hooks(Asking {
            abort: true,
            ..Default::default()
        })
    });

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end, TurnOutcome::new(StopReason::Aborted));
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant"]);
}

#[tokio::test]
async fn a_text_answer_after_wind_down_ends_without_a_retry_nudge() {
    let p = ScriptedProvider::new([
        tool_answer(&[("read", "Read", json!({}))]),
        text_answer("done with what I have"),
    ]);
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| {
        d.with_turn_caps(|_: &str| Some(turn_caps(|c| c.max_turn_tokens = 20)))
            .with_thresholds(Thresholds::default().wind_down(WindDown::at(0.5).unwrap()))
    });

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(end.wound_down.is_some());
    assert!(!end.ended_without_end_turn);
    assert_eq!(p.requests().len(), 2);
    assert!(matches!(
        agent.history().last(),
        Some(Message::Assistant(_))
    ));
}

#[tokio::test]
async fn with_the_policy_off_end_turn_is_an_ordinary_tool_call() {
    let p = ScriptedProvider::new([end_call("end", EndTurnStatus::Blocked), text_answer("done")]);
    let mut agent = with_policy(&p, false);

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 2);
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "tool", "assistant"]
    );
}

/// T78 review P3: the policy holds only while the model is offered
/// `EndTurn`. A host that turned it on with no such tool gets the implicit
/// end, not two nudges for a call the model cannot make.
#[tokio::test]
async fn the_policy_without_an_end_turn_tool_is_the_implicit_end() {
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            explicit_end_turn: true,
            tools: Some(Vec::new()),
            ..Default::default()
        },
    );

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 1);
}

/// T78 review 2, B3: every EndTurn of a mixed batch is rejected, not just
/// the first.
#[tokio::test]
async fn two_end_turns_in_a_mixed_batch_are_both_rejected() {
    let p = ScriptedProvider::new([
        tool_answer(&[
            ("a", END_TURN, json!({"status": "complete"})),
            ("read", "Read", json!({})),
            ("b", END_TURN, json!({"status": "complete"})),
        ]),
        end_call("end", EndTurnStatus::Complete),
    ]);
    let mut agent = with_policy(&p, true);

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    let sent = &p.requests()[1].messages;
    let errors: Vec<_> = sent
        .iter()
        .filter_map(|m| match m {
            Message::Tool(r) if r.is_error => Some(r.tool_call_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(errors, ["a", "b"]);
}

/// T78 review 2, B5: a refusal after two nudges is not an implicit end.
#[tokio::test]
async fn a_refusal_after_two_nudges_is_not_flagged_as_ended_without_end_turn() {
    let mut refused = text_answer("no");
    refused.stop_reason = StopReason::Refusal;
    let p = ScriptedProvider::new([text_answer("a"), text_answer("b"), refused]);
    let mut agent = with_policy(&p, true);

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::Refusal);
    assert!(!end.ended_without_end_turn);
}
