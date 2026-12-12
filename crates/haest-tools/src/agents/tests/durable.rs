//! Durable subagents: a member of a durable run keeps its own run under its
//! turn's key and its name, and goes on from it after a stop.

use std::{
    io,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use haest_core::{
    AssistantPart, LoopEvent, Message, StopReason, ToolCall,
    run::{MemoryRunStore, ReplayedRun, RunKey, RunStore, RunStoreRef, Served, ToolRecord},
    session::{SessionRecord, SessionSink, SessionSinkRef},
    tool::{JsonMap, ResumeCall, ToolContext},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{
    caps,
    support::{ForMain, Rig, Script, agent, call, now, say, spawns},
};
use crate::{
    agents::{AgentDirectory, AgentRef},
    jobs::tests::until,
};

mod kept;
mod newer;
mod omitted;
mod stored;

fn key() -> RunKey {
    RunKey::new("s1/1")
}

/// The member's script: it globs, then its next model call waits until its
/// turn stops, saying it got there.
fn globs_then_hangs(reached: &Arc<Notify>) -> Script {
    let reached = reached.clone();
    Box::new(move |_, n| {
        let reached = reached.clone();
        Box::pin(async move {
            if n == 0 {
                return vec![call("g1", "Glob", json!({"pattern": "*.txt"}))];
            }
            reached.notify_one();
            std::future::pending::<Vec<AssistantPart>>().await
        })
    })
}

/// The member's script after a restart: it answers `text`, and counts the
/// tool results each request carried.
fn answers(text: &'static str, seen: &Arc<Mutex<Vec<usize>>>) -> Script {
    let seen = seen.clone();
    now(move |req, _| {
        let results = req
            .messages
            .iter()
            .filter(|m| matches!(m, Message::Tool(_)));
        seen.lock().unwrap().push(results.count());
        say(text)
    })
}

/// A conversation whose agents keep their runs in `store`.
fn durable(main: Script, sub: Script, store: &MemoryRunStore) -> Rig {
    let mut r = Rig::new(main, sub, caps());
    let store = store.clone();
    r.adjust(move |d| d.with_run_store(store.clone()));
    r
}

async fn load(store: &MemoryRunStore, key: &str) -> Option<ReplayedRun> {
    store.load(&RunKey::new(key)).await.unwrap()
}

fn lines_with(store: &MemoryRunStore, key: &RunKey, text: &str) -> usize {
    store.lines(key).iter().filter(|l| l.contains(text)).count()
}

/// Every tool record of the run `key`, as a resume reads them back.
fn records(store: &MemoryRunStore, key: &RunKey) -> Vec<ToolRecord> {
    let lines = store.lines(key);
    let records = lines.iter().filter_map(|l| match serde_json::from_str(l) {
        Ok(SessionRecord::ToolState {
            key,
            call_id,
            state,
            ..
        }) => Some(ToolRecord::new(key, call_id, state)),
        _ => None,
    });
    records.collect()
}

fn input(value: Value) -> JsonMap {
    value.as_object().cloned().unwrap()
}

/// The Agent call `a` of main's durable run `s1/1`, run outside the loop;
/// `resumed` = what it recorded before a stop, for its run again.
fn agent_call(r: &Rig, store: &RunStoreRef, resumed: Option<Vec<ToolRecord>>) -> ToolContext {
    let ctx = ToolContext::new("/p", r.parent.ws.clone())
        .with_tool_call_id("a")
        .with_durable_run(key(), store.clone());
    match resumed {
        Some(records) => ctx.with_resumed_records(records),
        None => ctx,
    }
}

/// A turn suspended (a host that closes) while its foreground member ran:
/// the Agent call keeps no result, the member's run is kept under the turn's
/// key and its name, and the resume goes on with it there: the Glob it ran
/// is not run again, and its answer is the call's.
#[tokio::test(flavor = "multi_thread")]
async fn a_foreground_member_cut_off_with_its_turn_goes_on_from_its_own_run() {
    let store = MemoryRunStore::new();
    let reached = Arc::new(Notify::new());
    let main = spawns(
        json!({"description": "scout", "prompt": "find txt"}),
        "thanks",
    );
    let mut r = durable(main, globs_then_hangs(&reached), &store);
    let control = r.main.control();
    let stopper = async {
        reached.notified().await;
        control.suspend();
    };
    let turn = key();
    let (end, ()) = tokio::join!(r.main.run_durable(&turn, "go", &mut r.events), stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);

    assert!(load(&store, "s1/1").await.unwrap().end.is_none());
    assert_eq!(lines_with(&store, &key(), "\"toolCallId\":\"a\""), 0);
    assert_eq!(lines_with(&store, &key(), "\"agent\":\"started\""), 1);
    let child = load(&store, "s1/1/scout-1")
        .await
        .expect("the member's run");
    assert!(child.end.is_none(), "suspended, not ended");
    assert_eq!(
        lines_with(
            &store,
            &RunKey::new("s1/1/scout-1"),
            "\"toolCallId\":\"g1\""
        ),
        1
    );

    // Another process: the same store.
    let seen = Arc::default();
    let mut r = durable(
        now(|_, _| say("thanks")),
        answers("found a.txt", &seen),
        &store,
    );
    let out = r.main.resume_durable(&key(), &mut r.events).await.unwrap();
    assert_eq!((out.served, out.text.as_str()), (Served::Resumed, "thanks"));
    assert!(
        r.tool_results()
            .contains(&("found a.txt".to_string(), false)),
        "{:?}",
        r.tool_results()
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [1],
        "one model call, the Glob's result in it"
    );
    assert!(load(&store, "s1/1/scout-1").await.unwrap().end.is_some());
    assert!(
        r.ids("started")[0].starts_with("haest-scout-1-"),
        "it keeps its name"
    );
}

/// A member whose run ended before the stop (its answer never reached the
/// call): the call, run again, answers from the member's run, no model asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_whose_run_ended_answers_from_it_without_a_model_call() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let r = durable(now(|_, _| say("-")), now(|_, _| say("found it")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let first = tool
        .execute(spawn.clone(), &agent_call(&r, &at, None))
        .await
        .unwrap();
    assert_eq!(first.content, "found it");
    assert!(
        first.open_if_suspended,
        "a durable member's call is looked up again"
    );

    let saved = records(&store, &key());
    let a = ToolCall {
        id: "a".into(),
        name: "Agent".into(),
        input: spawn.clone(),
    };
    assert!(matches!(
        tool.on_resume_call(&a, &saved),
        Ok(ResumeCall::Lookup)
    ));
    assert!(matches!(
        tool.on_resume_call(&a, &[]),
        Ok(ResumeCall::Report)
    ));

    let seen = Arc::default();
    let r = durable(now(|_, _| say("-")), answers("asked again", &seen), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let again = tool
        .execute(spawn, &agent_call(&r, &at, Some(saved)))
        .await
        .unwrap();
    assert_eq!(again.content, "found it");
    assert!(seen.lock().unwrap().is_empty(), "no model was asked");
    assert_eq!(
        lines_with(&store, &key(), "\"agent\":\"started\""),
        1,
        "recorded once"
    );
}

/// Main's durable run `s1/1` in `store` starts the background member
/// `scout-1`, which globs and is suspended on its next model call (a host
/// that closes): nothing handed back.
async fn background_member_suspended(store: &MemoryRunStore) {
    let bg = json!({"description": "scout", "prompt": "find txt", "run_in_background": true});
    background_member_suspended_by(store, bg).await;
}

/// [`background_member_suspended`], started by the Agent call `bg`.
async fn background_member_suspended_by(store: &MemoryRunStore, bg: Value) {
    let reached = Arc::new(Notify::new());
    let mut r = durable(spawns(bg, "carry on"), globs_then_hangs(&reached), store);
    let end = r
        .main
        .run_durable(&key(), "go", &mut r.events)
        .await
        .unwrap();
    assert_eq!(end.text, "carry on");
    reached.notified().await;
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    assert!(
        r.for_main().is_empty(),
        "a suspended member hands nothing back"
    );
}

/// A background member cut off by a stop is taken on by the next process
/// ([`SubagentHub::adopt`]) under its own name: it goes on from its run,
/// SendMessage and StopAgent reach it, and its answer goes to main once,
/// recorded so a later resume does not take it on again.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_member_cut_off_is_taken_on_again_and_answers_once() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    background_member_suspended(&store).await;
    assert_eq!(lines_with(&store, &key(), "\"agent\":\"handed\""), 0);
    assert!(load(&store, "s1/1/scout-1").await.unwrap().end.is_none());

    // Another process: it waits for a word, then is stopped.
    let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let s = seen.clone();
    let hangs: Script = Box::new(move |req, _| {
        let results = req
            .messages
            .iter()
            .filter(|m| matches!(m, Message::Tool(_)));
        s.lock().unwrap().push(results.count());
        Box::pin(std::future::pending::<Vec<AssistantPart>>())
    });
    let mut r = durable(now(|_, _| say("ok")), hangs, &store);
    let saved = records(&store, &key());
    assert_eq!(r.hub.adopt(&saved, &at), ["scout-1"]);
    until(5000, || !seen.lock().unwrap().is_empty()).await;
    assert_eq!(*seen.lock().unwrap(), [1], "it went on after its Glob");
    assert_eq!(r.hub.running(), ["scout-1"]);
    let delivered = r.deliver(agent("main"), "scout-1", "hurry").unwrap();
    assert!(
        delivered.starts_with("Delivered to \"scout-1\""),
        "{delivered}"
    );
    assert!(r.hub.stop("scout-1"));
    r.settle(|r| !r.for_main().is_empty()).await;
    let ForMain::Answer(answer) = &r.for_main()[0] else {
        panic!("{:?}", r.for_main());
    };
    assert!(
        answer.starts_with("[Agent \"scout-1\" stopped early]"),
        "{answer}"
    );
    // Handed back, not taken in yet: a resume would hand it back again.
    assert_eq!(lines_with(&store, &key(), "\"agent\":\"handed\""), 0);
    // Main takes it in (a host calls this for each of main's user messages).
    r.hub.taken_in(&format!("{answer}\n\nand something else"));
    until(5000, || {
        lines_with(&store, &key(), "\"agent\":\"handed\"") == 1
    })
    .await;
    assert_eq!(lines_with(&store, &key(), "\"agent\":\"handed\""), 1);

    let r = durable(now(|_, _| say("ok")), now(|_, _| say("-")), &store);
    assert!(r.hub.adopt(&records(&store, &key()), &at).is_empty());
}

/// The Agent call of a background member, cut off before its result
/// landed: the resume answers it from its record, and starts nothing (the
/// member is taken on with the others, [`SubagentHub::adopt`]).
#[tokio::test(flavor = "multi_thread")]
async fn a_background_call_cut_off_is_answered_from_its_record() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let spawn = input(json!({"description": "scout", "prompt": "p", "run_in_background": true}));
    let r = durable(now(|_, _| say("-")), now(|_, _| say("done")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let first = tool
        .execute(spawn.clone(), &agent_call(&r, &at, None))
        .await
        .unwrap();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    let a = ToolCall {
        id: "a".into(),
        name: "Agent".into(),
        input: spawn,
    };
    let Ok(ResumeCall::Answer(out)) = tool.on_resume_call(&a, &records(&store, &key())) else {
        panic!("a background call answers from its record");
    };
    assert_eq!(out.content, first.content);
}

/// A name a member had before a restart is not given to a new one: a
/// message for the old name never reaches a newcomer.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_used_before_a_restart_is_not_given_again() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let spawn = input(json!({"description": "scout", "prompt": "p"}));
    let r = durable(now(|_, _| say("-")), now(|_, _| say("one")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    tool.execute(spawn.clone(), &agent_call(&r, &at, None))
        .await
        .unwrap();

    let r = durable(now(|_, _| say("-")), now(|_, _| say("two")), &store);
    assert!(r.hub.adopt(&records(&store, &key()), &at).is_empty());
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let ctx = ToolContext::new("/p", r.parent.ws.clone())
        .with_tool_call_id("b")
        .with_durable_run(key(), at.clone());
    tool.execute(spawn, &ctx).await.unwrap();
    let runs: Vec<String> = store.keys().iter().map(ToString::to_string).collect();
    assert_eq!(runs, ["s1/1", "s1/1/scout-1", "s1/1/scout-1-1"]);
    let one = load(&store, "s1/1/scout-1").await.unwrap();
    assert_eq!(
        one.end.unwrap().text,
        "one",
        "the old member's run is its own"
    );
}

/// Outside a durable run nothing changes: nothing is recorded, the member
/// keeps no run, and its answer lands as ever.
#[tokio::test(flavor = "multi_thread")]
async fn outside_a_durable_run_a_member_keeps_no_run_and_its_call_stays_as_ever() {
    let store = MemoryRunStore::new();
    let main = spawns(json!({"description": "scout", "prompt": "p"}), "thanks");
    let mut r = durable(main, now(|_, _| say("found")), &store);
    r.turn("go").await;
    assert!(r.texts().contains(&"found".to_string()));
    assert!(store.keys().is_empty(), "{:?}", store.keys());
    let result = r.events.iter().find_map(|e| match e {
        LoopEvent::ToolResult { output, .. } => Some(output.clone()),
        _ => None,
    });
    assert!(!result.unwrap().open_if_suspended);
}

/// Budgets on, each member at most $0.40 and 15 minutes.
fn budgeted() -> crate::agents::SubagentCaps {
    crate::agents::SubagentCaps {
        usd: 0.4,
        time: std::time::Duration::from_secs(15 * 60),
        budgets: haest_core::caps::SubagentBudgets::Capped,
        ..caps()
    }
}

/// A foreground member that globbed, then was suspended with its turn: the
/// first process's Agent call, `ctx` its context; the store keeps it.
async fn suspended_foreground(store: &MemoryRunStore, ctx: impl Fn(&Rig) -> ToolContext) {
    let reached = Arc::new(Notify::new());
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let mut r = Rig::new(now(|_, _| say("-")), globs_then_hangs(&reached), budgeted());
    let s = store.clone();
    r.adjust(move |d| d.with_run_store(s.clone()));
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let turn = tokio_util::sync::CancellationToken::new();
    let ctx = ctx(&r).with_cancel(turn.clone());
    let stopper = async {
        reached.notified().await;
        turn.cancel();
    };
    let (first, ()) = tokio::join!(tool.execute(spawn, &ctx), stopper);
    assert!(first.unwrap().open_if_suspended);
    assert!(load(store, "s1/1/scout-1").await.unwrap().end.is_none());
}

/// The member's Agent call run again in another process, `ctx` its
/// context there: what it answers.
async fn resumed_foreground(
    store: &MemoryRunStore,
    adjust: impl Fn(&Rig),
    ctx: impl Fn(&Rig, &RunStoreRef, Vec<ToolRecord>) -> ToolContext,
) -> Result<String, String> {
    let at = RunStoreRef::new(store.clone());
    let seen = Arc::default();
    let mut r = Rig::new(
        now(|_, _| say("-")),
        answers("found a.txt", &seen),
        budgeted(),
    );
    let s = store.clone();
    r.adjust(move |d| d.with_run_store(s.clone()));
    adjust(&r);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let ctx = ctx(&r, &at, records(store, &key()));
    let again = tool.execute(spawn, &ctx).await;
    again.map(|out| out.content).map_err(|e| e.to_string())
}

/// A foreground member that ran 8 of its 15 minutes before a stop goes on
/// with 12 minutes left of its turn: its time was fitted when it started,
/// not again when it goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_member_is_not_refused_by_its_starts_time_fit() {
    use std::time::Duration;
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    suspended_foreground(&store, |r| {
        agent_call(r, &at, None).with_turn_time_left(Duration::from_secs(20 * 60))
    })
    .await;
    let again = resumed_foreground(
        &store,
        |_| {},
        |r, at, saved| {
            agent_call(r, at, Some(saved)).with_turn_time_left(Duration::from_secs(12 * 60))
        },
    )
    .await;
    assert_eq!(again.as_deref(), Ok("found a.txt"));
    assert!(load(&store, "s1/1/scout-1").await.unwrap().end.is_some());
}

/// A foreground member whose $0.40 was held when it started goes on when
/// less is left of the conversation's budget: what it spent so far is on
/// the ledger already, so it holds what still fits, never refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_member_is_not_refused_by_its_starts_spend_hold() {
    use haest_core::{Usage, caps::ConversationCap};
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    suspended_foreground(&store, |r| {
        r.parent.ledger.set_cap(ConversationCap::Usd(1.0));
        agent_call(r, &at, None)
    })
    .await;
    // Another process: $0.70 of the $1 is spent, $0.30 is left.
    let again = resumed_foreground(
        &store,
        |r| {
            r.parent.ledger.set_cap(ConversationCap::Usd(1.0));
            r.parent.ledger.charge(&Usage::default().with_cost_usd(0.7));
        },
        |r, at, saved| agent_call(r, at, Some(saved)),
    )
    .await;
    assert_eq!(again.as_deref(), Ok("found a.txt"));
}

/// The hub is not idle from the moment adopt names a member it took on:
/// a host that waits for its subagents waits for that one too.
#[tokio::test]
async fn a_hub_that_took_a_member_on_is_busy_from_then_on() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let reached = Arc::new(Notify::new());
    let bg = json!({"description": "scout", "prompt": "find txt", "run_in_background": true});
    let mut r = durable(spawns(bg, "carry on"), globs_then_hangs(&reached), &store);
    r.main
        .run_durable(&key(), "go", &mut r.events)
        .await
        .unwrap();
    reached.notified().await;
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);

    let r = durable(now(|_, _| say("ok")), now(|_, _| say("done")), &store);
    assert_eq!(r.hub.adopt(&records(&store, &key()), &at), ["scout-1"]);
    assert!(!r.hub.idle(), "idle right after it took scout-1 on");
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
}

/// Every tool record of every run in `store`.
fn all_records(store: &MemoryRunStore) -> Vec<ToolRecord> {
    let keys = store.keys();
    keys.iter().flat_map(|k| records(store, k)).collect()
}

/// Main -> foreground "a" -> background "b", suspended. The next process
/// takes "b" on at once; its answer waits for "a", which comes back when
/// main's turn goes on, and "a" reads it: main never gets it.
#[tokio::test(flavor = "multi_thread")]
async fn a_nested_background_answer_goes_to_the_member_that_started_it() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let reached = Arc::new(Notify::new());
    let main = spawns(
        json!({"description": "a", "name": "a", "prompt": "pa"}),
        "thanks",
    );
    let hit = reached.clone();
    let sub: Script = Box::new(move |req, _| {
        let hit = hit.clone();
        Box::pin(async move {
            let a = req.system.contains("You are agent \"a\"");
            let asked = req.messages.iter().any(|m| matches!(m, Message::Tool(_)));
            if a && !asked {
                let b = json!({"description": "b", "name": "b", "prompt": "pb", "run_in_background": true});
                return vec![call("b1", "Agent", b)];
            }
            if a {
                hit.notify_one();
            }
            std::future::pending::<Vec<AssistantPart>>().await
        })
    });
    let mut r = durable(main, sub, &store);
    let control = r.main.control();
    let stopper = async {
        reached.notified().await;
        control.suspend();
    };
    let turn = key();
    let (end, ()) = tokio::join!(r.main.run_durable(&turn, "go", &mut r.events), stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    let runs: Vec<String> = store.keys().iter().map(ToString::to_string).collect();
    assert_eq!(runs, ["s1/1", "s1/1/a", "s1/1/a/b"]);
    assert!(r.for_main().is_empty());

    // Another process.
    let a_read: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = a_read.clone();
    let sub = now(move |req, _| {
        if req.system.contains("You are agent \"a\"") {
            seen.lock()
                .unwrap()
                .extend(super::support::texts(&req.messages));
            say("a-done")
        } else {
            say("b-done")
        }
    });
    let mut r = durable(now(|_, _| say("thanks")), sub, &store);
    assert_eq!(r.hub.adopt(&all_records(&store), &at), ["b"]);
    // "b" answers at once; main's turn has not gone on yet.
    until(2000, || {
        store
            .lines(&RunKey::new("s1/1/a/b"))
            .iter()
            .any(|l| l.contains("run_end"))
    })
    .await;
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    assert!(r.for_main().is_empty(), "{:?}", r.for_main());
    let out = r.main.resume_durable(&key(), &mut r.events).await.unwrap();
    assert_eq!(out.text, "thanks");
    assert!(
        a_read.lock().unwrap().iter().any(|t| t.contains("b-done")),
        "\"a\" never heard its own background member's answer"
    );
    assert!(r.for_main().is_empty(), "{:?}", r.for_main());
}

/// Main -> foreground "a" -> background "b"; "a" answers its call, and the
/// turn is suspended after, with "b" still at work. "a" never comes back
/// (its call has its answer), so the next process hands "b"'s answer to
/// main at once instead of holding it for "a".
#[tokio::test(flavor = "multi_thread")]
async fn a_nested_background_answer_whose_starter_answered_before_the_stop_goes_to_main() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let reached = Arc::new(Notify::new());
    let hit = reached.clone();
    let main: Script = Box::new(move |_, n| {
        let hit = hit.clone();
        Box::pin(async move {
            if n == 0 {
                let a = json!({"description": "a", "name": "a", "prompt": "pa"});
                return vec![call("a1", "Agent", a)];
            }
            hit.notify_one();
            std::future::pending::<Vec<AssistantPart>>().await
        })
    });
    let sub: Script = Box::new(move |req, _| {
        Box::pin(async move {
            let a = req.system.contains("You are agent \"a\"");
            let asked = req.messages.iter().any(|m| matches!(m, Message::Tool(_)));
            match (a, asked) {
                (true, false) => {
                    let b = json!({"description": "b", "name": "b", "prompt": "pb", "run_in_background": true});
                    vec![call("b1", "Agent", b)]
                }
                (true, true) => say("a-done"),
                _ => std::future::pending::<Vec<AssistantPart>>().await,
            }
        })
    });
    let mut r = durable(main, sub, &store);
    let control = r.main.control();
    let stopper = async {
        reached.notified().await;
        control.suspend();
    };
    let turn = key();
    let (end, ()) = tokio::join!(r.main.run_durable(&turn, "go", &mut r.events), stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    assert!(
        load(&store, "s1/1/a").await.unwrap().end.is_some(),
        "a ended"
    );
    assert!(load(&store, "s1/1/a/b").await.unwrap().end.is_none());

    // Another process.
    let sub = now(|_, _| say("b-done"));
    let r = durable(now(|_, _| say("thanks")), sub, &store);
    assert_eq!(r.hub.adopt(&all_records(&store), &at), ["b"]);
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    let told = r.for_main();
    assert!(
        told.iter()
            .any(|t| matches!(t, ForMain::Answer(a) if a.contains("b-done"))),
        "held for a starter that never comes back: {told:?}"
    );
}

/// A message delivered to a member ("it reads it at its next step") that
/// is suspended before that step is read when it goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_delivered_before_a_suspend_is_read_after_the_resume() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let reached = Arc::new(Notify::new());
    let bg = json!({"description": "scout", "prompt": "find txt", "run_in_background": true});
    let mut r = durable(spawns(bg, "carry on"), globs_then_hangs(&reached), &store);
    r.main
        .run_durable(&key(), "go", &mut r.events)
        .await
        .unwrap();
    reached.notified().await;
    let said = r
        .deliver(agent("main"), "scout-1", "hurry: only /p")
        .unwrap();
    assert!(said.contains("reads it at its next step"), "{said}");
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);

    let read: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = read.clone();
    let sub = now(move |req, _| {
        seen.lock()
            .unwrap()
            .extend(super::support::texts(&req.messages));
        say("done")
    });
    let mut r = durable(now(|_, _| say("ok")), sub, &store);
    assert_eq!(r.hub.adopt(&records(&store, &key()), &at), ["scout-1"]);
    r.settle(|r| !r.for_main().is_empty()).await;
    assert!(
        read.lock().unwrap().iter().any(|t| t.contains("hurry")),
        "the delivered message was lost with the suspend: {:?}",
        read.lock().unwrap()
    );
}

/// The same for a foreground member, suspended with its starter's turn (its
/// caller stops): its call keeps no result, so what it had not read is kept
/// for its resume, not only put in that answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_delivered_to_a_foreground_member_before_its_turn_was_suspended_is_read_after_the_resume()
 {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let reached = Arc::new(Notify::new());
    let fg = json!({"description": "scout", "prompt": "find txt"});
    let mut r = durable(spawns(fg, "thanks"), globs_then_hangs(&reached), &store);
    let control = r.main.control();
    let hub = r.hub.clone();
    let stopper = async {
        reached.notified().await;
        let message = crate::agents::AgentMessage::new(agent("main"), "scout-1", "hurry: only /p");
        hub.deliver(message).unwrap();
        // A host that closes: main's turn first (the Agent call's caller).
        control.suspend();
    };
    let turn = key();
    let (end, ()) = tokio::join!(r.main.run_durable(&turn, "go", &mut r.events), stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    r.hub.suspend_all();
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    assert!(load(&store, "s1/1/scout-1").await.unwrap().end.is_none());

    let read: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = read.clone();
    let sub = now(move |req, _| {
        seen.lock()
            .unwrap()
            .extend(super::support::texts(&req.messages));
        say("found a.txt")
    });
    let mut r = durable(now(|_, _| say("thanks")), sub, &store);
    assert!(r.hub.adopt(&records(&store, &key()), &at).is_empty());
    let out = r.main.resume_durable(&key(), &mut r.events).await.unwrap();
    assert_eq!(out.text, "thanks");
    assert!(
        read.lock().unwrap().iter().any(|t| t.contains("hurry")),
        "the delivered message was lost with the suspend: {:?}",
        read.lock().unwrap()
    );
}

/// Only a member that goes on later counts as suspended: one outside a
/// durable run is stopped, as `stop_all` stops it.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_member_of_a_durable_run_counts_as_suspended() {
    let store = MemoryRunStore::new();
    let bg = json!({"description": "scout", "prompt": "find txt", "run_in_background": true});
    let reached = Arc::new(Notify::new());
    let mut r = durable(
        spawns(bg.clone(), "carry on"),
        globs_then_hangs(&reached),
        &store,
    );
    r.turn("go").await;
    reached.notified().await;
    let halted = r.hub.suspend_all();
    let counted = (halted.stopped, halted.suspended);
    assert_eq!(counted, (1, 0), "a member outside a durable run is stopped");
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);

    let reached = Arc::new(Notify::new());
    let mut r = durable(spawns(bg, "carry on"), globs_then_hangs(&reached), &store);
    r.main
        .run_durable(&key(), "go", &mut r.events)
        .await
        .unwrap();
    reached.notified().await;
    let halted = r.hub.suspend_all();
    let counted = (halted.stopped, halted.suspended);
    assert_eq!(counted, (0, 1), "a member of a durable run");
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
}

/// A foreground member whose caller's stop is final (a Code program's
/// deadline, StopCode: [`ToolContext::final_stop`]) is stopped, not
/// suspended: its run ends, and its call's record says it does not come
/// back, so no resume waits for it. With no final stop, the same caller's
/// stop suspends it, as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_whose_callers_stop_is_final_is_stopped_not_suspended() {
    use tokio_util::sync::CancellationToken;
    for last in [true, false] {
        let store = MemoryRunStore::new();
        let at = RunStoreRef::new(store.clone());
        let reached = Arc::new(Notify::new());
        let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
        let mut r = Rig::new(now(|_, _| say("-")), globs_then_hangs(&reached), caps());
        let s = store.clone();
        r.adjust(move |d| d.with_run_store(s.clone()));
        let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
        let (turn, for_good) = (CancellationToken::new(), CancellationToken::new());
        let ctx = agent_call(&r, &at, None)
            .with_cancel(turn.clone())
            .with_final_stop(for_good.clone());
        let stopper = async {
            reached.notified().await;
            if last {
                for_good.cancel();
            }
            turn.cancel();
        };
        let (out, ()) = tokio::join!(tool.execute(spawn, &ctx), stopper);
        out.unwrap();
        let ended = load(&store, "s1/1/scout-1").await.unwrap().end.is_some();
        let said = |what: &str| lines_with(&store, &key(), &format!("\"agent\":\"{what}\""));
        assert_eq!(
            (ended, said("handed"), said("suspended")),
            if last { (true, 1, 0) } else { (false, 0, 1) },
            "a final stop: {last}"
        );
    }
}

/// A StopAgent call that may have run before a stop runs again on resume:
/// stopping twice is harmless, and a member already gone is "not running".
/// A SendMessage call is reported, never sent again.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_agent_call_runs_again_on_resume_and_a_message_is_not_sent_again() {
    let r = Rig::new(now(|_, _| say("-")), now(|_, _| say("-")), caps());
    let tools = r.hub.tools_for(&AgentRef::main());
    let how = |name: &str| {
        let tool = tools.iter().find(|t| t.name() == name).expect(name);
        let call = ToolCall {
            id: "c".into(),
            name: name.into(),
            input: JsonMap::new(),
        };
        tool.on_resume_call(&call, &[]).unwrap()
    };
    assert!(matches!(how("TaskStop"), ResumeCall::Rerun));
    assert!(matches!(how("SendMessage"), ResumeCall::Report));
}

/// A run store whose records for the call's run never land.
struct Unwritable(MemoryRunStore);

struct Lost;

#[async_trait]
impl SessionSink for Lost {
    fn append(&self, _record: &SessionRecord) {}
    async fn flush(&self) -> io::Result<()> {
        Err(io::Error::other("the disk is full"))
    }
}

#[async_trait]
impl RunStore for Unwritable {
    fn sink(&self, _key: &RunKey) -> SessionSinkRef {
        Lost.into()
    }
    async fn load(&self, key: &RunKey) -> io::Result<Option<ReplayedRun>> {
        self.0.load(key).await
    }
}

/// The member's start is recorded before it runs: when the record does not
/// land, the spawn is refused and the member never runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_whose_start_cannot_be_recorded_never_runs() {
    let store = MemoryRunStore::new();
    let seen = Arc::default();
    let r = durable(now(|_, _| say("-")), answers("ran", &seen), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let lost = RunStoreRef::new(Unwritable(MemoryRunStore::new()));
    let spawn = input(json!({"description": "scout", "prompt": "p"}));
    let refused = tool.execute(spawn, &agent_call(&r, &lost, None)).await;
    let err = refused.expect_err("refused").to_string();
    assert!(err.contains("could not be recorded"), "{err}");
    assert!(seen.lock().unwrap().is_empty(), "the member ran");
    assert!(store.keys().is_empty());
    assert!(r.hub.running().is_empty());
}
