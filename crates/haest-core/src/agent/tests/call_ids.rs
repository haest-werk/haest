//! A provider that repeats call ids (`call_0` in every answer), in a plain
//! run: each call gets an id of its own in the conversation, the one its
//! start streams, and keeps it however the history changes. A durable run's
//! twin is in durable/tests/ids.rs.

use std::collections::HashSet;

use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    compaction::{CompactionOptions, compact},
    messages::AssistantMessage,
};

/// Two calls under `call_0`, one answer each, then `text`.
fn two_answers_of_call_0(text: &str) -> [AssistantMessage; 3] {
    [
        echo("call_0", json!({"v": 1})),
        echo("call_0", json!({"v": 2})),
        text_answer(text),
    ]
}

#[tokio::test]
async fn a_repeated_call_id_streams_as_the_id_the_call_is_given() {
    let p = ScriptedProvider::new(two_answers_of_call_0("done"));
    let (mut agent, _) = agent_with(&p, Opts::default());
    let events = collect(&mut agent, "go").await;

    let [started, answered, results] = told_call_ids(&events);
    assert_eq!(started, answered);
    assert_eq!(started, results);
    let own: HashSet<&str> = started.iter().copied().collect();
    assert_eq!(own.len(), 2, "each call its own id: {started:?}");
    // The model reads each result under its own call.
    let sent = &p.requests()[2].messages;
    let answered_in_history = sent.iter().filter_map(|m| match m {
        Message::Tool(r) => Some(r.tool_call_id.as_str()),
        _ => None,
    });
    assert_eq!(answered_in_history.collect::<Vec<_>>(), started);
}

/// An id stays taken once a call had it, after a compaction summarised that
/// call away too: a host that showed the earlier call holds it still.
#[tokio::test]
async fn an_id_a_compaction_summarised_away_is_not_given_again() {
    let [first, second, answer] = two_answers_of_call_0("two");
    let p = ScriptedProvider::new([
        first,
        text_answer("one"),
        text_answer("THE SUMMARY"),
        second,
        answer,
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let before = collect(&mut agent, "go").await;
    let cfg = CompactionOptions {
        keep_recent: 1,
        ..CompactionOptions::new(1)
    };
    let done = compact(&mut agent, &CancellationToken::new(), &cfg).await;
    assert!(done.unwrap().is_some(), "compacted");
    let calls_kept = agent.history().iter().filter_map(|m| match m {
        Message::Assistant(a) => a.tool_calls().next(),
        _ => None,
    });
    assert_eq!(calls_kept.count(), 0, "the call was summarised away");
    let after = collect(&mut agent, "again").await;

    let [earlier, ..] = told_call_ids(&before);
    let [later, ..] = told_call_ids(&after);
    assert_eq!(earlier, ["call_0"]);
    assert_eq!(later.len(), 1);
    assert_ne!(later, earlier, "an earlier call's id given again");
}
