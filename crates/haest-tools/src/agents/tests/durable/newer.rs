//! An Agent call's records a newer haest wrote, with kinds of record this
//! haest does not know.

use std::sync::{Arc, Mutex};

use haest_core::{
    ToolCall,
    run::{MemoryRunStore, RunStore, RunStoreRef, ToolRecord},
    session::SessionRecord,
    tool::ResumeCall,
};
use serde_json::json;

use super::{
    ForMain, agent_call, answers, background_member_suspended, durable, input, key, now, records,
    say,
};
use crate::agents::AgentRef;

/// A record a newer haest added to an Agent call is skipped, and the call
/// goes on with its member: the call's records failed to read whole, and
/// the call was answered as interrupted, its member's run left behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_record_a_newer_haest_added_leaves_the_member_to_go_on() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    let spawn = input(json!({"description": "scout", "prompt": "find txt"}));
    let r = durable(now(|_, _| say("-")), now(|_, _| say("found it")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    tool.execute(spawn.clone(), &agent_call(&r, &at, None))
        .await
        .unwrap();
    let mut saved = records(&store, &key());
    let first = saved[0].clone();
    let steered = json!({"agent": "steered", "text": "hurry"});
    saved.push(ToolRecord::new(first.key, first.call_id, steered));

    let a = ToolCall {
        id: "a".into(),
        name: "Agent".into(),
        input: spawn.clone(),
    };
    let how = tool.on_resume_call(&a, &saved);
    assert!(matches!(how, Ok(ResumeCall::Lookup)), "{how:?}");
    let r = durable(now(|_, _| say("-")), now(|_, _| say("asked again")), &store);
    let tool = r.hub.tools_for(&AgentRef::main())[0].clone();
    let again = tool.execute(spawn, &agent_call(&r, &at, Some(saved))).await;
    assert_eq!(
        again.map(|out| out.content).ok().as_deref(),
        Some("found it")
    );
}

/// A background member whose Agent call holds a record of a kind a newer
/// haest added is taken on again from the call's other records, and goes
/// on from its own run: the record is skipped. Left behind, the member
/// would be dropped mid-task, and the model would start a fresh one to
/// redo its work, side effects included.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_member_a_newer_haest_recorded_is_taken_on_again() {
    let store = MemoryRunStore::new();
    let at = RunStoreRef::new(store.clone());
    background_member_suspended(&store).await;
    let first = records(&store, &key())[0].clone();
    store.sink(&key()).append(&SessionRecord::ToolState {
        t: 1,
        key: first.key,
        call_id: first.call_id,
        state: json!({"agent": "released", "by": "a newer haest"}),
    });

    let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
    let mut r = durable(now(|_, _| say("ok")), answers("went on", &seen), &store);
    assert_eq!(r.hub.adopt(&records(&store, &key()), &at), ["scout-1"]);
    r.settle(|r| !r.for_main().is_empty()).await;
    assert_eq!(*seen.lock().unwrap(), [1], "it went on after its Glob");
    let told = r.for_main();
    let [ForMain::Answer(answer)] = told.as_slice() else {
        panic!("its answer for main: {told:?}");
    };
    assert!(answer.contains("went on"), "{answer}");
}
