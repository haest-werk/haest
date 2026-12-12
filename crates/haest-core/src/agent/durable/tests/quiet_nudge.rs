//! The turn's one quiet nudge across a resume: a run stopped after it
//! landed does not get it again, and a run that began after an earlier
//! turn's still gets its own.

use serde_json::json;

use super::*;
use crate::{
    agent::turn::{EMPTY_REPROMPT, QUIET_NUDGE as NUDGE},
    messages::{Nudge, StopReason, UserMessage},
    run::RunKey,
    testing::{error_answer, text_answer, tool_answer},
};

/// The quiet nudge as the loop writes it: marked as its own.
fn nudge() -> Message {
    Message::User(UserMessage::nudged(NUDGE, Nudge::Quiet))
}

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
            nudge(),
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
            nudge(),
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
            nudge(),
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
        nudge(),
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
    assert_eq!(p.requests().len(), 1);
    let quiet = |m: &&Message| matches!(m, Message::User(u) if u.nudge == Some(Nudge::Quiet));
    assert_eq!(
        agent.history().iter().filter(quiet).count(),
        2,
        "the earlier one and its own"
    );
    assert_eq!(guards(&events), Vec::<&str>::new(), "its reply was hidden");
}

/// Stopped once the nudge landed, and the resumed reply acts: the nudge's
/// notice, as the run wrote it, is told right before the reply (T142).
#[tokio::test]
async fn a_resumed_reply_to_the_nudge_that_acts_shows_the_notice() {
    let key = RunKey::new("job");
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(text_answer("Now I'll run the tests.")),
            nudge(),
        ],
    );
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Echo", json!({"v": 1}))]),
        text_answer("All green."),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p, &store, Vec::new());
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(guards(&events), [NUDGE]);
    let at = |f: &dyn Fn(&LoopEvent) -> bool| events.iter().position(f).unwrap();
    let notice = at(&|e| matches!(e, LoopEvent::Guard { .. }));
    let call = at(&|e| matches!(e, LoopEvent::ToolCallStart { .. }));
    assert!(notice < call, "{events:?}");
}

/// Stopped on a reply to the nudge that failed: the resume asks the model
/// again past the failed answer, and that call is the reply. An empty
/// reply ends the turn unshown, with neither the re-prompt nor a second
/// nudge (it once counted the failed answer as the reply).
#[tokio::test]
async fn a_failed_reply_to_the_nudge_leaves_the_resumed_call_its_reply() {
    let key = RunKey::new("job");
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(text_answer("Now I'll run the tests.")),
            nudge(),
            Message::Assistant(error_answer("overloaded")),
        ],
    );
    let p = ScriptedProvider::new([text_answer(""), text_answer("unused")]);
    let mut agent = nudged(&p, &store, Vec::new());
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(p.requests().len(), 1);
    assert!(!guards(&events).contains(&EMPTY_REPROMPT));
    let shown = events
        .iter()
        .any(|e| matches!(e, LoopEvent::TextDelta { .. } | LoopEvent::Assistant { .. }));
    assert!(!shown, "the reply to the nudge was shown");
}

/// A nudged durable turn's text is the answer the human was shown, not the
/// reply to the nudge the loop kept from them: in the run's outcome, and in
/// its stored end, which a second run of the same key serves again.
#[tokio::test]
async fn a_nudged_runs_text_is_the_answer_shown() {
    let key = RunKey::new("job");
    let store = MemoryRunStore::new();
    let p = ScriptedProvider::new([
        text_answer("Here is the answer."),
        text_answer("<!-- empty -->"),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p, &store, Vec::new());

    let first = agent
        .run_durable(&key, "go", &mut Vec::new())
        .await
        .unwrap();
    assert_eq!(p.requests().len(), 2, "the nudge went out");
    assert_eq!(first.text, "Here is the answer.");
    let again = agent
        .run_durable(&key, "go", &mut Vec::new())
        .await
        .unwrap();
    assert_eq!(again.text, "Here is the answer.", "the stored end");
    assert_eq!(p.requests().len(), 2, "served from the store");
}
