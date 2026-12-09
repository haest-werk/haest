//! The host's `before_turn_end` at an explicit end: asked while the answer
//! is last in history, its continuation, its error, and a repair it runs.

use super::*;

/// The hook keeps an explicit end going once; a steer queued after it did
/// (as the end's result lands) takes the next end's hook's place.
#[tokio::test]
async fn an_explicit_end_can_continue_once_through_the_hook() {
    let p = ScriptedProvider::new([
        end_call("first", EndTurnStatus::Blocked),
        end_call("last", EndTurnStatus::Blocked),
        end_call("final", EndTurnStatus::Complete),
    ]);
    let host = Arc::new(Asking {
        go_on: Mutex::new(vec!["check the rest"]),
        ..Default::default()
    });
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let control = agent.control();
    let end = agent
        .run("go", &mut |ev| {
            if matches!(ev, LoopEvent::ToolResult { ref call, .. } if call.id == "first") {
                control.steer("next end");
            }
        })
        .await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    let requests = p.requests();
    assert_eq!(requests.len(), 3);
    let sent = &requests[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "tool", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "check the rest"));
    let sent = &requests[2].messages;
    assert_eq!(roles(&sent[4..]), ["assistant", "tool", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "next end"));
    let turn_end = Asked::TurnEnd {
        assistant_last: true,
    };
    let seen = host.seen.lock().unwrap();
    assert!(matches!(
        seen.as_slice(),
        [Asked::Answer { .. }, a, Asked::Answer { .. }, Asked::Answer { .. }, b]
            if *a == turn_end && *b == turn_end
    ));
}

/// T78 review B2: a hook's error after the tool ran is not an interrupt. The
/// call's real result lands, so history pairs and no false "interrupted by
/// the user" is read back.
#[tokio::test]
async fn a_turn_end_hook_error_after_a_sole_end_turn_keeps_the_real_result() {
    struct Fails;
    #[async_trait]
    impl AgentHooks for Fails {
        async fn before_turn_end(
            &self,
            _: &mut Agent,
            _: &TurnOutcome,
            _: &CancellationToken,
        ) -> Result<Option<String>, crate::error::BoxError> {
            Err("the host's check broke".into())
        }
    }
    let p = ScriptedProvider::new([end_call("end", EndTurnStatus::Complete)]);
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| d.with_hooks(Fails));

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::Error);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    let Some(Message::Tool(result)) = agent.history().last() else {
        panic!("the call has a result");
    };
    assert_eq!(result.tool_call_id, "end");
    assert_eq!(result.content, "complete");
    assert!(!result.is_error);
}

/// T78 review 2, B1: a `before_turn_end` hook that compacts answers the
/// history's open calls (`answer_dropped_calls`). The sole EndTurn is open
/// while the host is asked, so exactly one result lands for it: the real one.
#[tokio::test]
async fn a_hook_that_repairs_history_does_not_answer_the_open_end_turn_twice() {
    struct Repairs;
    #[async_trait]
    impl AgentHooks for Repairs {
        async fn before_turn_end(
            &self,
            agent: &mut Agent,
            _: &TurnOutcome,
            _: &CancellationToken,
        ) -> Result<Option<String>, crate::error::BoxError> {
            agent.answer_dropped_calls();
            Ok(None)
        }
    }
    let p = ScriptedProvider::new([end_call("end", EndTurnStatus::Complete)]);
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| d.with_hooks(Repairs));

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    let Some(Message::Tool(result)) = agent.history().last() else {
        panic!("the call has a result");
    };
    assert_eq!(result.content, "complete");
}
