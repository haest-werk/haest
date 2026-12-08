//! The hooks around an answer in a resumed run: asked again about the answer
//! the run stopped after when the records cannot say they returned, not when
//! they can.

use std::sync::Mutex;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    EndTurnStatus, ToolError,
    deps::AgentHooks,
    error::BoxError,
    messages::{AssistantMessage, StopReason, ToolResultMessage},
    run::{RunKey, Served, input_hash, replay_run},
    testing::{text_answer, tool_answer},
};

/// An explicit-end agent on `p`, its runs in `store`, its `EndTurn` validating
/// the status as the built-in tool does.
fn explicit_durable(p: &ScriptedProvider, store: &MemoryRunStore) -> Agent {
    let end_tool = FnTool::arc("EndTurn", true, |input, _| async move {
        let status = input["status"]
            .as_str()
            .ok_or_else(|| ToolError::Input("EndTurn takes a status".into()))?
            .parse::<EndTurnStatus>()
            .map_err(|error| ToolError::Input(error.to_string()))?;
        Ok(ToolOutput::text(status.as_str()))
    });
    let opts = Opts {
        tools: Some(vec![end_tool, echo_tool()]),
        explicit_end_turn: true,
        ..Default::default()
    };
    let (mut agent, _) = agent_with(p, opts);
    agent.map_deps(|d| d.with_run_store(store.clone()));
    agent
}

/// A run's records up to `messages`: the `run` line, then each message, as
/// a process that stopped before `run_end` would have written them.
fn shell(key: &RunKey, messages: &[Message]) -> MemoryRunStore {
    let store = MemoryRunStore::new();
    let sink = crate::run::RunStore::sink(&store, key);
    let records = std::iter::once(SessionRecord::Run {
        t: 1,
        key: key.clone(),
        input_hash: input_hash("go"),
        base: 0,
    })
    .chain(
        messages
            .iter()
            .cloned()
            .map(|message| SessionRecord::Message {
                t: 2,
                n: None,
                message,
            }),
    );
    for record in records {
        sink.append(&record);
    }
    store
}

fn tool_result(id: &str, name: &str, content: &str, is_error: bool) -> Message {
    Message::Tool(ToolResultMessage {
        tool_call_id: id.into(),
        tool_name: name.into(),
        content: content.into(),
        is_error,
        media: Vec::new(),
    })
}

/// A host that, asked about an answer, says so and never returns: the
/// process dies inside the hook.
struct DiesInTheHook(Arc<Notify>);

#[async_trait]
impl AgentHooks for DiesInTheHook {
    async fn after_model_call(
        &self,
        _: &mut Agent,
        _: &AssistantMessage,
        _: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.0.notify_one();
        std::future::pending().await
    }
}

fn answer(calls: &[&str]) -> Asked {
    Asked::Answer {
        calls: calls.iter().map(ToString::to_string).collect(),
        last: true,
    }
}

/// A run on `store` killed while the host looked at its answer, one call of
/// the read-only `Log`.
async fn killed_in_the_hook(store: &MemoryRunStore, key: &RunKey) {
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Log", json!({}))])]);
    let tools = [logging_tool(&Arc::default(), true)];
    let (mut agent, _) = durable(&p, store, &tools, None);
    let died = Arc::new(Notify::new());
    agent.map_deps(|d| d.with_hooks(DiesInTheHook(died.clone())));
    kill_when(&died, agent.run_durable(key, "go", &mut no_events())).await;
}

/// The second process: an agent on `p` asking `host`, its `Log` writing to
/// the host's log.
fn resumer(p: &ScriptedProvider, store: &MemoryRunStore, host: &Arc<Asking>) -> Agent {
    let tools = [logging_tool(&host.seen, true)];
    let (mut agent, _) = durable(p, store, &tools, None);
    agent.map_deps(|d| d.with_hooks(host.clone()));
    agent
}

#[tokio::test]
async fn a_run_killed_in_the_hook_after_a_model_call_asks_again_before_its_calls_run() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    killed_in_the_hook(&store, &key).await;

    let p2 = ScriptedProvider::new([text_answer("done")]);
    let host = Arc::new(Asking::default());
    let resumed = resumer(&p2, &store, &host)
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(
        (resumed.served, resumed.stop_reason),
        (Served::Resumed, StopReason::EndTurn)
    );
    let seen = host.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [
            answer(&["c1"]),
            Asked::Tool("c1".into()),
            answer(&[]),
            Asked::TurnEnd {
                assistant_last: true
            }
        ]
    );
}

#[tokio::test]
async fn a_hook_that_refuses_on_resume_leaves_no_call_without_a_result() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    killed_in_the_hook(&store, &key).await;

    let p2 = ScriptedProvider::new([]);
    let host = Arc::new(Asking {
        refuse: Some("not now"),
        ..Default::default()
    });
    let resumed = resumer(&p2, &store, &host)
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(resumed.stop_reason, StopReason::Error);
    assert_eq!(*host.seen.lock().unwrap(), [answer(&["c1"])], "no tool ran");
    assert!(p2.requests().is_empty());
    let run = replay_run(&store.lines(&key).join("\n")).unwrap();
    assert!(run.pending.is_empty(), "{:?}", run.pending);
}

/// A host that, asked about an answer, suspends the run: it closes again.
struct SuspendsInTheHook;

#[async_trait]
impl AgentHooks for SuspendsInTheHook {
    async fn after_model_call(
        &self,
        agent: &mut Agent,
        _: &AssistantMessage,
        _: &CancellationToken,
    ) -> Result<(), BoxError> {
        agent.control().suspend();
        Ok(())
    }
}

#[tokio::test]
async fn a_resume_suspended_in_the_hook_leaves_the_calls_to_the_next_resume() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    killed_in_the_hook(&store, &key).await;

    let tools = [logging_tool(&Arc::default(), true)];
    let (mut agent, _) = durable(&ScriptedProvider::new([]), &store, &tools, None);
    agent.map_deps(|d| d.with_hooks(SuspendsInTheHook));
    let suspended = agent.run_durable(&key, "go", &mut no_events()).await;
    assert_eq!(suspended.unwrap().stop_reason, StopReason::Aborted);
    // As after a kill: the next resume asks about the answer again.
    let run = replay_run(&store.lines(&key).join("\n")).unwrap();
    assert_eq!(run.pending.len(), 1, "{:?}", run.pending);
}

#[tokio::test]
async fn a_run_killed_after_a_call_answered_does_not_ask_about_its_answer_again() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let tools = [
        Probe::new("Write", false, &log).arc(),
        Probe::new("Pay", false, &log).hangs(&hung).arc(),
    ];
    let p = ScriptedProvider::new([tool_answer(&[
        ("c1", "Write", json!({})),
        ("c2", "Pay", json!({})),
    ])]);
    let (mut agent, _) = durable(&p, &store, &tools, None);
    kill_when(&hung, agent.run_durable(&key, "go", &mut no_events())).await;
    drop(agent);

    let p2 = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p2, &store, &tools, None);
    let host = Arc::new(Asking::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    // Only the answer the resumed turn got: the hook had returned about the
    // first one before its calls ran.
    assert_eq!(
        *host.seen.lock().unwrap(),
        [
            answer(&[]),
            Asked::TurnEnd {
                assistant_last: true
            }
        ]
    );
}

#[tokio::test]
async fn a_sole_end_turn_whose_end_record_never_landed_finishes_without_a_model_call() {
    let key = RunKey::new("job");
    let answer = tool_answer(&[("end", "EndTurn", json!({"status": "needs_input"}))]);
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(answer),
            tool_result("end", "EndTurn", "needs_input", false),
        ],
    );
    let p = ScriptedProvider::new([]);
    let mut agent = explicit_durable(&p, &store);
    let mut events = Vec::new();

    let resumed = agent.run_durable(&key, "go", &mut events).await.unwrap();

    assert_eq!(resumed.served, Served::Resumed);
    assert_eq!(resumed.end_status, Some(EndTurnStatus::NeedsInput));
    assert!(!resumed.ended_without_end_turn);
    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert!(p.requests().is_empty(), "no model call on resume");
    let outcome = events
        .iter()
        .find_map(LoopEvent::to_turn_outcome)
        .expect("turn_end");
    assert_eq!(outcome.end_status, Some(EndTurnStatus::NeedsInput));
    assert_eq!(agent.history().len(), 3, "no second tool result landed");
}

#[tokio::test]
async fn a_mixed_end_turn_whose_end_record_never_landed_still_lets_the_model_read_results() {
    let key = RunKey::new("job");
    let answer = tool_answer(&[
        ("read", "Echo", json!({"v": 1})),
        ("mixed", "EndTurn", json!({"status": "blocked"})),
    ]);
    let store = shell(
        &key,
        &[
            Message::user("go"),
            Message::Assistant(answer),
            tool_result("read", "Echo", "echo:1", false),
            tool_result("mixed", "EndTurn", crate::agent::turn::MIXED_END_TURN, true),
        ],
    );
    let p = ScriptedProvider::new([tool_answer(&[(
        "end",
        "EndTurn",
        json!({"status": "complete"}),
    )])]);
    let mut agent = explicit_durable(&p, &store);

    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(resumed.end_status, Some(EndTurnStatus::Complete));
    assert_eq!(p.requests().len(), 1);
    let sent = &p.requests()[0].messages;
    assert!(matches!(sent.last(), Some(Message::Tool(r))
        if r.tool_call_id == "mixed" && r.is_error));
}

#[tokio::test]
async fn a_run_whose_answer_landed_without_its_end_asks_before_the_turn_ends_again() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let first = Arc::new(Asking::default());
    agent.map_deps(|d| d.with_hooks(first.clone()));
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    // A fresh run asks as a plain turn does.
    assert_eq!(
        *first.seen.lock().unwrap(),
        [
            answer(&[]),
            Asked::TurnEnd {
                assistant_last: true
            }
        ]
    );
    // The run's end never landed.
    let store = torn(&store, &key, 1);

    let p2 = ScriptedProvider::new([text_answer("checked")]);
    let (mut agent, _) = durable(&p2, &store, &[], None);
    let host = Arc::new(Asking {
        go_on: Mutex::new(vec!["check it again"]),
        ..Default::default()
    });
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(
        (resumed.served, resumed.text.as_str()),
        (Served::Resumed, "checked")
    );
    let sent = &p2.requests()[0].messages;
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "check it again"));
    assert_eq!(
        *host.seen.lock().unwrap(),
        [
            answer(&[]),
            Asked::TurnEnd {
                assistant_last: true
            },
            answer(&[]),
            Asked::TurnEnd {
                assistant_last: true
            }
        ]
    );
}
