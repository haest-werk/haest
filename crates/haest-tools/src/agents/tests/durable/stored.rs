//! A member whose run ended answers its call again from the run's `run_end`
//! record: how it ended comes back with it, from a line this haest writes
//! and from one an older haest wrote.

use std::sync::Arc;

use haest_core::{
    messages::ErrorKind,
    remedy::Limit,
    run::{MemoryRunStore, RunKey, RunStore, RunStoreRef},
    session::SessionRecord,
};
use serde_json::{Value, json};

use super::{
    super::lifecycle::Lifecycle, Rig, agent_call, caps, durable, input, key, now, records, say,
};
use crate::agents::{AgentRef, Ending};

/// The member "scout-1" of main's durable run answers its Agent call, and
/// its run's end is then written as `end` (a `run_end` line's fields after
/// its kind, time and key). The call, run again in another process: how the
/// member ended, the call's text, and whether the call is an error.
async fn answered_again_from(end: Value) -> (Ending, String, bool) {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let r = durable(now(|_, _| say("-")), now(|_, _| say("what I have")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    tool.execute(spawn.clone(), &agent_call(&r, &at, None))
        .await
        .unwrap();
    let saved = records(&store, &key());

    let member = RunKey::new("s1/1/scout-1");
    let mut line =
        json!({"type": "run_end", "t": 9, "key": member.as_str(), "text": "what I have"});
    line.as_object_mut()
        .unwrap()
        .extend(end.as_object().unwrap().clone());
    let record: SessionRecord = serde_json::from_value(line).unwrap();
    store.sink(&member).append(&record);

    let lifecycle = Arc::new(Lifecycle::default());
    let mut r = Rig::with_lifecycle(
        now(|_, _| say("-")),
        now(|_, _| say("asked again")),
        caps(),
        lifecycle.clone(),
    );
    r.adjust(move |d| d.with_run_store(store.clone()));
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let out = tool
        .execute(spawn, &agent_call(&r, &at, Some(saved)))
        .await
        .unwrap();
    let ending = lifecycle.ends().pop().expect("the member's end").ending;
    (ending, out.content, out.is_error)
}

/// A member that wound down comes back stopped early when its call is
/// answered again from its record, as it did the first time.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_end_that_wound_down_comes_back_stopped_early() {
    let wound = json!({"stopReason": "end_turn", "woundDown": "turn_usd"});
    let (ending, text, is_error) = answered_again_from(wound).await;
    assert!(matches!(ending, Ending::Capped { .. }), "{ending:?}");
    assert!(text.contains("what I have"), "{text}");
    assert!(is_error, "{text}");
}

/// Regression: a meter word this haest does not know (a newer haest's, read
/// after a downgrade) read as none, so a member that wound down came back as
/// one that answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_end_that_wound_down_on_a_newer_meter_comes_back_stopped_early() {
    let wound = json!({"stopReason": "end_turn", "woundDown": "moon_phase"});
    let (ending, text, is_error) = answered_again_from(wound).await;
    assert!(matches!(ending, Ending::Capped { .. }), "{ending:?}");
    assert!(is_error, "{text}");
}

/// The cap that stopped a member and the sort of its failure come back with
/// its stored end.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_end_keeps_the_cap_that_stopped_it_and_its_failures_sort() {
    let capped = json!({
        "stopReason": "max_tokens",
        "error": "Turn stopped: 3 model calls",
        "limit": {"setting": "subagent_steps", "value": 3},
    });
    let (ending, _, is_error) = answered_again_from(capped).await;
    let steps = Some(Limit::SubagentSteps(3));
    assert!(
        matches!(&ending, Ending::Capped { limit, .. } if *limit == steps),
        "{ending:?}"
    );
    assert!(is_error);

    let failed =
        json!({"stopReason": "error", "error": "no credit", "errorKind": "payment_required"});
    let (ending, text, is_error) = answered_again_from(failed).await;
    let kind = Some(ErrorKind::PaymentRequired);
    assert!(
        matches!(&ending, Ending::Failed { kind: k, .. } if *k == kind),
        "{ending:?}"
    );
    assert!(is_error, "{text}");
}

/// A `run_end` an older haest wrote, with none of those fields, reads as it
/// always did: an answer is an answer, a cap a cap that names no setting.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_end_an_older_haest_wrote_still_reads() {
    let (ending, text, is_error) = answered_again_from(json!({"stopReason": "end_turn"})).await;
    assert_eq!(ending, Ending::Answered);
    assert_eq!((text.as_str(), is_error), ("what I have", false));

    let capped = json!({"stopReason": "max_tokens", "error": "Turn stopped: 3 model calls"});
    let (ending, _, is_error) = answered_again_from(capped).await;
    assert!(
        matches!(&ending, Ending::Capped { limit: None, .. }),
        "{ending:?}"
    );
    assert!(is_error);
}
