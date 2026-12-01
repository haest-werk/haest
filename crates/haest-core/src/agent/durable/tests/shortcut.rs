//! P1: a run key, the run and run_end records, the finished-run shortcut;
//! and that nothing is durable unless the host asks.

use serde_json::json;

use super::*;
use crate::{
    messages::StopReason,
    run::{RunError, Served, input_hash},
    testing::{text_answer, tool_answer},
};

#[tokio::test]
async fn a_second_start_with_the_same_key_returns_the_stored_result_and_asks_no_model() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Echo", json!({"v": 1}))]),
        text_answer("done"),
    ]);
    let (mut agent, _) = durable(&p, &store, &[echo_tool()], None);
    let first = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!((first.served, first.text.as_str()), (Served::Fresh, "done"));

    // Another process: a model that has nothing to say, the same store.
    let silent = ScriptedProvider::new([]);
    let (mut again, _) = durable(&silent, &store, &[echo_tool()], None);
    let mut events = no_events();
    let second = again.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(second.served, Served::Stored);
    assert_eq!(silent.requests().len(), 0);
    assert!(events.is_empty(), "a stored result emits nothing");
    assert_eq!(
        (second.stop_reason, second.text, second.usage),
        (first.stop_reason, first.text, first.usage)
    );
}

#[tokio::test]
async fn the_same_key_with_another_input_is_refused() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    let written = store.lines(&key);

    let mut events = no_events();
    let refused = agent.run_durable(&key, "something else", &mut events).await;

    match refused {
        Err(RunError::InputMismatch {
            key: k,
            stored,
            given,
        }) => {
            assert_eq!(k, key);
            assert_eq!(
                (stored, given),
                (input_hash("go"), input_hash("something else"))
            );
        }
        other => panic!("not refused: {other:?}"),
    }
    assert_eq!(p.requests().len(), 1, "only the first run asked the model");
    assert!(events.is_empty());
    assert_eq!(store.lines(&key), written, "nothing was written");
}

#[tokio::test]
async fn a_run_writes_its_start_first_and_its_end_last() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    let kinds: Vec<String> = store
        .lines(&key)
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["type"]
                .as_str()
                .unwrap()
                .into()
        })
        .collect();
    assert_eq!(kinds.first().map(String::as_str), Some("run"));
    assert_eq!(kinds.last().map(String::as_str), Some("run_end"));
    assert!(kinds.iter().any(|k| k == "turn"));
    assert_eq!(kinds.iter().filter(|k| *k == "message").count(), 2);
}

/// Each `turn` record says something the one before it did not: a step
/// whose boundary changed no count writes none of its own after its last
/// tool result's.
#[tokio::test]
async fn no_turn_record_repeats_the_counts_of_the_one_before_it() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Echo", json!({"v": 1}))]),
        tool_answer(&[("c2", "Echo", json!({"v": 2}))]),
        text_answer("done"),
    ]);
    let (mut agent, _) = durable(&p, &store, &[echo_tool()], None);
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    // The counts a `turn` record keeps, the times aside.
    let counts: Vec<Value> = (store.lines(&key).iter())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|v| v["type"] == "turn")
        .map(|mut v| {
            let record = v.as_object_mut().unwrap();
            record.remove("t");
            record.remove("elapsedMs");
            v
        })
        .collect();
    // Three model calls, two tool results.
    assert_eq!(counts.len(), 5, "{counts:#?}");
    for pair in counts.windows(2) {
        assert_ne!(pair[0], pair[1], "a turn record says nothing new");
    }
}

#[tokio::test]
async fn a_run_that_ends_in_an_error_stays_resumable() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    // Out of script: the model call fails.
    let failing = ScriptedProvider::new([]);
    let (mut agent, _) = durable(&failing, &store, &[], None);
    let failed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!(failed.stop_reason, StopReason::Error);

    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut again, _) = durable(&p, &store, &[], None);
    let retried = again
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(retried.served, Served::Resumed);
    assert_eq!(
        (retried.stop_reason, retried.text.as_str()),
        (StopReason::EndTurn, "done")
    );
    assert_eq!(p.requests().len(), 1);
}

/// A run stopped mid-tool: by `stop` on its control, then run to its end.
/// How it ended, and the model calls it made.
async fn stopped(
    store: &MemoryRunStore,
    key: &RunKey,
    stop: fn(&crate::AgentControl),
) -> crate::run::RunOutcome {
    let started = Arc::new(Notify::new());
    let signal = started.clone();
    let slow = FnTool::arc("Slow", false, move |_, ctx| {
        let signal = signal.clone();
        async move {
            signal.notify_one();
            ctx.cancel().cancelled().await;
            Ok(ToolOutput::text("stopped"))
        }
    });
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Slow", json!({}))])]);
    let (mut agent, _) = durable(&p, store, &[slow], None);
    let (control, mut events) = (agent.control(), no_events());
    let run = agent.run_durable(key, "go", &mut events);
    let stopper = async {
        started.notified().await;
        stop(&control);
    };
    let (end, ()) = tokio::join!(run, stopper);
    end.unwrap()
}

/// The human's interrupt ([`abort`](crate::AgentControl::abort)) ends the
/// run: a second start returns how it ended and asks no model. A host that
/// stops it to go on later ([`suspend`](crate::AgentControl::suspend))
/// leaves it resumable.
#[tokio::test]
async fn an_interrupted_run_ended_and_a_suspended_one_goes_on() {
    for (stop, ends) in [
        (crate::AgentControl::abort as fn(&crate::AgentControl), true),
        (crate::AgentControl::suspend, false),
    ] {
        let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
        let end = stopped(&store, &key, stop).await;
        assert_eq!(end.stop_reason, StopReason::Aborted);

        let p = ScriptedProvider::new([text_answer("went on")]);
        let (mut again, _) = durable(&p, &store, &[], None);
        let second = again.resume_durable(&key, &mut no_events()).await.unwrap();
        if ends {
            assert_eq!(second.served, Served::Stored, "the interrupt ended it");
            assert_eq!(second.stop_reason, StopReason::Aborted);
            assert!(p.requests().is_empty());
        } else {
            assert_eq!(second.served, Served::Resumed, "suspended, it goes on");
            assert_eq!(second.text, "went on");
        }
    }
}

#[tokio::test]
async fn a_durable_run_without_a_store_is_refused_and_does_nothing() {
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let mut events = no_events();
    let refused = agent
        .run_durable(&RunKey::new("job"), "go", &mut events)
        .await;
    assert!(matches!(refused, Err(RunError::NoStore)));
    assert!(events.is_empty() && p.requests().is_empty() && agent.history().is_empty());
}

/// A host that hands no store and no key gets today's turn: tools see no
/// run, no effect key, no resume; nothing is written anywhere new.
#[tokio::test]
async fn a_host_that_hands_no_store_and_no_key_gets_a_plain_turn() {
    let log: Log = Arc::default();
    let tools = [Probe::new("Write", false, &log).arc()];
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Write", json!({}))]),
        text_answer("done"),
    ]);
    let opts = Opts {
        tools: Some(tools.to_vec()),
        ..Default::default()
    };
    let (mut agent, hooks) = agent_with(&p, opts);
    let end = agent.run("go", &mut no_events()).await;

    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].resumed, seen[0].effect_key.clone()), (false, None));
    assert_eq!(*hooks.persisted.lock().unwrap(), agent.history());
}

#[tokio::test]
async fn a_plain_turn_never_touches_the_store_it_was_handed() {
    let store = MemoryRunStore::new();
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Echo", json!({"v": 1}))]),
        text_answer("done"),
    ]);
    let (mut agent, _) = durable(&p, &store, &[echo_tool()], None);
    let _ = agent.run("go", &mut no_events()).await;
    assert!(store.keys().is_empty());
}

/// A suspend (a session closed mid-tool) leaves the calls it kept from
/// starting with no result, as a kill does: the resume's redo plan answers
/// them, and nothing tells the model the user interrupted.
#[tokio::test]
async fn a_suspend_leaves_the_calls_it_kept_from_starting_to_the_resume() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let started = Arc::new(Notify::new());
    let signal = started.clone();
    let slow = FnTool::arc("Slow", false, move |_, ctx| {
        let signal = signal.clone();
        async move {
            signal.notify_one();
            ctx.cancel().cancelled().await;
            Ok(ToolOutput::text("stopped"))
        }
    });
    let p = ScriptedProvider::new([tool_answer(&[
        ("c1", "Slow", json!({})),
        ("c2", "Echo", json!({"v": 2})),
    ])]);
    let (mut agent, _) = durable(&p, &store, &[slow, echo_tool()], None);
    let (control, mut events) = (agent.control(), no_events());
    let run = agent.run_durable(&key, "go", &mut events);
    let stopper = async {
        started.notified().await;
        control.suspend();
    };
    let (end, ()) = tokio::join!(run, stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    let answered = |id: &str| {
        store
            .lines(&key)
            .iter()
            .any(|l| l.contains(&format!("\"toolCallId\":\"{id}\"")))
    };
    assert!(answered("c1"), "the call that started keeps its own answer");
    assert!(!answered("c2"), "the call kept from starting has no result");

    let p = ScriptedProvider::new([text_answer("went on")]);
    let (mut again, _) = durable(&p, &store, &[echo_tool()], None);
    let resumed = again.resume_durable(&key, &mut no_events()).await.unwrap();
    assert_eq!(resumed.served, Served::Resumed);
    let read: Vec<(String, String)> = (p.requests()[0].messages.iter())
        .filter_map(|m| match m {
            Message::Tool(r) => Some((r.tool_call_id.clone(), r.content.clone())),
            _ => None,
        })
        .collect();
    let ids: Vec<&str> = read.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["c1", "c2"], "{read:?}");
    assert!(
        !read.iter().any(|(_, text)| text.contains("by the user")),
        "{read:?}"
    );
}

/// A call whose answer asks to stay open ([`ToolOutput::open_if_suspended`]:
/// a subagent cut off with its caller) has no result after a suspend, as
/// after a kill, so the resume asks its tool again; after the human's
/// interrupt its answer lands as any call's does.
#[tokio::test]
async fn a_call_that_stays_open_has_no_result_after_a_suspend_and_its_answer_after_an_interrupt() {
    for (stop, lands) in [
        (
            crate::AgentControl::suspend as fn(&crate::AgentControl),
            false,
        ),
        (crate::AgentControl::abort, true),
    ] {
        let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
        let started = Arc::new(Notify::new());
        let signal = started.clone();
        let sub = FnTool::arc("Sub", false, move |_, ctx| {
            let signal = signal.clone();
            async move {
                signal.notify_one();
                ctx.cancel().cancelled().await;
                Ok(ToolOutput::text("cut short").with_open_if_suspended(true))
            }
        });
        let p = ScriptedProvider::new([tool_answer(&[("c1", "Sub", json!({}))])]);
        let (mut agent, _) = durable(&p, &store, &[sub], None);
        let control = agent.control();
        let mut events = no_events();
        let run = agent.run_durable(&key, "go", &mut events);
        let stopper = async {
            started.notified().await;
            stop(&control);
        };
        let (end, ()) = tokio::join!(run, stopper);
        assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
        let answered = store.lines(&key).iter().any(|l| l.contains("cut short"));
        assert_eq!(
            answered,
            lands,
            "stopped by {}",
            ["suspend", "abort"][usize::from(lands)]
        );
        let shown = events
            .iter()
            .any(|e| matches!(e, LoopEvent::ToolResult { .. }));
        assert_eq!(shown, lands, "a result that did not land is not shown");
    }
}

#[test]
fn an_answer_stays_open_only_when_asked() {
    assert!(!ToolOutput::text("x").open_if_suspended);
    let open = ToolOutput::text("x").with_open_if_suspended(true);
    assert!(open.open_if_suspended);
    let json = serde_json::to_value(ToolOutput::text("x")).unwrap();
    assert!(json.get("openIfSuspended").is_none(), "{json}");
}

/// A turn suspended while the model answered (its stream cut, the partial
/// answer kept, the run not ended): the resume's request does not end on
/// that partial answer, which a provider would read as text to go on from.
#[tokio::test]
async fn a_resume_after_a_suspend_mid_answer_does_not_end_on_the_partial_answer() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let mut cut = text_answer("Let me look at the fi");
    cut.stop_reason = StopReason::Aborted;
    let p = ScriptedProvider::new([cut]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let stopped = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!(stopped.stop_reason, StopReason::Aborted);

    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut again, _) = durable(&p, &store, &[], None);
    let resumed = again.resume_durable(&key, &mut no_events()).await.unwrap();
    assert_eq!(resumed.served, Served::Resumed);
    let sent = &p.requests()[0].messages;
    assert!(matches!(sent.last(), Some(Message::User(_))), "{sent:?}");
    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
}
