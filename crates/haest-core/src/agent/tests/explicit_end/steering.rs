//! Input steered into a turn under the explicit-end policy (T68): what
//! arrives before the end joins the turn, what arrives after waits.

use super::*;

/// Steering that arrives once the end's result landed is too late for this
/// turn: it waits for the next one.
#[tokio::test]
async fn a_sole_end_turn_ends_and_late_input_waits_for_the_next_turn() {
    let p = ScriptedProvider::new([end_call("end", EndTurnStatus::NeedsInput)]);
    let mut agent = with_policy(&p, true);
    let control = agent.control();
    let mut events = Vec::new();
    let end = agent
        .run("go", &mut |ev| {
            if matches!(ev, LoopEvent::ToolResult { .. }) {
                control.steer("next turn");
            }
            events.push(ev);
        })
        .await;

    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(end.end_status, Some(EndTurnStatus::NeedsInput));
    assert_eq!(
        events.last().and_then(LoopEvent::to_turn_outcome),
        Some(end)
    );
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    let landed = results(&events);
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].tool_call_id, "end");
    assert!(!landed[0].is_error);
    assert_eq!(control.take_queued().as_deref(), Some("next turn"));
}

/// T68: a line steered while the model streams a text-only answer joins the
/// turn at the next step, as under the implicit end. It takes the place of
/// the protocol nudge and does not use up one of its retries.
#[tokio::test]
async fn input_steered_during_a_text_only_answer_joins_the_turn_instead_of_the_nudge() {
    let p = ScriptedProvider::new([
        text_answer("working on it"),
        end_call("end", EndTurnStatus::Complete),
    ]);
    let mut agent = with_policy(&p, true);
    let control = agent.control();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer("also say banana");
            }
        })
        .await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    assert!(!end.ended_without_end_turn);
    let sent = &p.requests()[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "also say banana"));
    assert_eq!(control.take_queued(), None);
}

/// T68: a line steered while the model streams the answer that ends the turn
/// (a sole EndTurn) is read in the same turn: the call's result lands, the
/// text lands after it, the model answers again. The hook is not asked about
/// an end that did not happen.
#[tokio::test]
async fn input_steered_during_the_explicit_end_step_continues_the_turn() {
    let p = ScriptedProvider::new([
        end_call("first", EndTurnStatus::Complete),
        end_call("last", EndTurnStatus::Complete),
    ]);
    let host = Arc::new(Asking::default());
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let control = agent.control();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer("one more thing");
            }
        })
        .await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    let requests = p.requests();
    assert_eq!(requests.len(), 2);
    let sent = &requests[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "tool", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "one more thing"));
    let asked = host.seen.lock().unwrap();
    let ends = asked
        .iter()
        .filter(|a| matches!(a, Asked::TurnEnd { .. }))
        .count();
    assert_eq!(ends, 1, "only the real end asks the hook");
}
