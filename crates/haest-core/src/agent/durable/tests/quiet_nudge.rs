//! The turn's one quiet nudge across a resume: a run stopped after it
//! landed does not get it again, and a run that began after an earlier
//! turn's still gets its own.

use serde_json::json;

use super::*;
use crate::{
    messages::StopReason,
    run::RunKey,
    testing::{text_answer, tool_answer},
};

/// An opted-in agent on `p` with Echo, its runs in `store`.
fn nudged(p: &ScriptedProvider, store: &MemoryRunStore, history: Vec<Message>) -> Agent {
    let opts = Opts {
        history,
        ..Default::default()
    };
    let (mut agent, _) = agent_with(p, opts);
    agent.map_deps(|d| d.with_run_store(store.clone()).with_facts(Nudges));
    agent
}

fn guards(events: &[LoopEvent]) -> Vec<&str> {
    let texts = events.iter().filter_map(|e| match e {
        LoopEvent::Guard { text } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// Stopped once the nudge landed: the resumed call is its reply, so a
/// text reply ends the turn unshown and no second nudge goes out.
#[tokio::test]
async fn a_run_stopped_after_the_nudge_resumes_on_its_reply() {
    let key = RunKey::new("job");
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(text_answer("Now I'll run the tests.")),
            Message::user(NUDGE),
        ],
    );
    let p = ScriptedProvider::new([text_answer("<!-- empty -->"), text_answer("unused")]);
    let mut agent = nudged(&p, &store, Vec::new());
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
    let shown = events.iter().any(|e| {
        matches!(e, LoopEvent::TextDelta { text } if text.contains("empty"))
            || matches!(e, LoopEvent::Assistant { message } if message.text().contains("empty"))
    });
    assert!(!shown, "the reply to the nudge was shown");
}

/// Stopped once the reply to the nudge landed: the turn ends on it, with
/// neither the re-prompt (it said nothing) nor a second nudge.
#[tokio::test]
async fn a_run_stopped_after_the_reply_to_the_nudge_ends_on_it() {
    let key = RunKey::new("job");
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(text_answer("Now I'll run the tests.")),
            Message::user(NUDGE),
            Message::Assistant(text_answer("")),
        ],
    );
    let p = ScriptedProvider::new([text_answer("unused")]);
    let mut agent = nudged(&p, &store, Vec::new());
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(p.requests().len(), 0);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// Stopped in the tools the reply to the nudge called: the turn goes on,
/// and its next text reply ends it with no second nudge.
#[tokio::test]
async fn a_run_stopped_in_the_nudges_tools_ends_without_a_second_nudge() {
    let key = RunKey::new("job");
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(text_answer("Now I'll run the tests.")),
            Message::user(NUDGE),
            Message::Assistant(tool_answer(&[("c1", "Echo", json!({"v": 1}))])),
            tool_result("c1", "Echo", "echo:1", false),
        ],
    );
    let p = ScriptedProvider::new([text_answer("All green."), text_answer("unused")]);
    let mut agent = nudged(&p, &store, Vec::new());
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// The run's own messages say whether its turn spent the nudge: an
/// earlier turn's leaves the resumed turn's text reply its own.
#[tokio::test]
async fn an_earlier_turns_nudge_leaves_a_resumed_turn_its_own() {
    let earlier = vec![
        Message::user("earlier"),
        Message::Assistant(text_answer("earlier answer")),
        Message::user(NUDGE),
        Message::Assistant(text_answer("")),
    ];
    let key = RunKey::new("job");
    let run = [
        Message::user("go"),
        Message::Assistant(text_answer("Now I'll run the tests.")),
    ];
    let store = shell_at(&key, earlier.len(), &run);
    let p = ScriptedProvider::new([text_answer(""), text_answer("unused")]);
    let mut agent = nudged(&p, &store, earlier);
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(guards(&events), [NUDGE]);
    assert_eq!(p.requests().len(), 1);
}
