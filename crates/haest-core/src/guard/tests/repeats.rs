//! The repeat cap: one tool call with the same input and the same result,
//! counted anywhere in the turn, nudged at half the cap and stopped at it.

use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// `n` calls of one tool with the same input.
pub(super) fn same(n: usize) -> Vec<crate::messages::AssistantMessage> {
    (0..n)
        .map(|i| echo(&format!("t{i}"), json!({"v": "x"})))
        .collect()
}

#[tokio::test]
async fn the_same_call_with_the_same_result_is_nudged_at_half_the_cap_and_stopped_at_the_cap() {
    let p = ScriptedProvider::new(same(20));
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_repeats = 4));
    let events = collect(&mut agent, "go").await;
    assert_eq!(p.requests().len(), 4);
    assert_eq!(end(&events).0, StopReason::MaxTokens);
    assert_eq!(guards(&events), 1);
}

#[tokio::test]
async fn the_nudge_reaches_the_model_as_input_and_the_human_as_a_notice_never_as_their_own_message()
{
    let mut script = same(3);
    script.push(text_answer("done"));
    let p = ScriptedProvider::new(script);
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_repeats = 4));
    let events = collect(&mut agent, "go").await;
    assert_eq!(count(&events, |e| matches!(e, LoopEvent::User { .. })), 1);
    let users = agent
        .history()
        .iter()
        .filter(|m| matches!(m, Message::User(_)))
        .count();
    assert_eq!(users, 2);
    // The request after the nudge carried it.
    let sent_after = &p.requests()[2].messages;
    assert!(matches!(sent_after.last(), Some(Message::User(_))));
}

#[tokio::test]
async fn a_call_whose_result_changes_is_progress_not_a_loop() {
    let n = Arc::new(AtomicU64::new(0));
    let counter = FnTool::arc("Echo", false, move |_, _| {
        let n = n.fetch_add(1, Ordering::SeqCst);
        async move { Ok(ToolOutput::text(n.to_string())) }
    });
    let mut script = same(10);
    script.push(text_answer("done"));
    let p = ScriptedProvider::new(script);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            tools: Some(vec![counter]),
            ..capped(|l| l.max_repeats = 2)
        },
    );
    let events = collect(&mut agent, "go").await;
    assert_eq!(p.requests().len(), 11);
    assert_eq!(end(&events).0, StopReason::EndTurn);
}

#[tokio::test]
async fn key_order_does_not_hide_a_repeat() {
    let p = ScriptedProvider::new([
        echo("a", json!({"x": 1, "y": 2})),
        echo("b", json!({"y": 2, "x": 1})),
        echo("c", json!({"x": 1, "y": 2})),
    ]);
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_repeats = 2));
    collect(&mut agent, "go").await;
    assert_eq!(p.requests().len(), 2);
}

#[tokio::test]
async fn an_a_b_a_b_cycle_is_caught() {
    let cycle = (0..20).map(|i| {
        echo(
            &format!("t{i}"),
            json!({"v": if i % 2 == 1 { "b" } else { "a" }}),
        )
    });
    let p = ScriptedProvider::new(cycle);
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_repeats = 3));
    collect(&mut agent, "go").await;
    assert_eq!(p.requests().len(), 5);
}

/// Regression (T149): the setting's docs said "in a row"; the cap counts the
/// same call anywhere in the turn, whatever other calls come between.
#[tokio::test]
async fn the_same_call_counts_anywhere_in_the_turn_with_other_calls_between() {
    // a, d1, a, d3, a, d5, ...: never twice in a row, each `d` distinct.
    let spread = (0..20).map(|i| {
        let v = if i % 2 == 0 {
            "a".into()
        } else {
            format!("d{i}")
        };
        echo(&format!("t{i}"), json!({ "v": v }))
    });
    let mut script: Vec<_> = spread.collect();
    script.push(text_answer("done"));
    let p = ScriptedProvider::new(script);
    let (mut agent, _) = agent_with(&p, capped(|l| l.max_repeats = 3));
    let events = collect(&mut agent, "go").await;
    // The third `a` is the fifth call.
    assert_eq!(p.requests().len(), 5);
    assert_eq!(end(&events).0, StopReason::MaxTokens);
}
