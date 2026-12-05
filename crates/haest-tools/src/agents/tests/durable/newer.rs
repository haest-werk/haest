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
    ForMain, agent_call, answers, background_member_suspended, durable, input, key, lines_with,
    now, records, say,
};
use crate::{agents::AgentRef, jobs::tests::until};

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
/// haest added is not taken on again: that record may say the member is
/// done with, its answer handed back, and an answer is never handed twice.
/// Its starter is told instead, once (owed till taken in, as an answer
/// is), so an answer still owed is never lost without a word. It was taken
/// on and ran again.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_member_a_newer_haest_recorded_is_not_taken_on_again() {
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
    let r = durable(now(|_, _| say("ok")), answers("ran again", &seen), &store);
    assert!(r.hub.adopt(&records(&store, &key()), &at).is_empty());
    let told = r.for_main();
    let [ForMain::Answer(note)] = told.as_slice() else {
        panic!("one note for main: {told:?}");
    };
    assert!(note.contains("\"scout-1\""), "{note}");
    assert!(r.hub.settled(std::time::Duration::from_secs(5)).await);
    assert!(seen.lock().unwrap().is_empty(), "it ran again");

    r.hub.taken_in(note);
    until(5000, || {
        lines_with(&store, &key(), "\"agent\":\"handed\"") == 1
    })
    .await;
    let r = durable(now(|_, _| say("ok")), now(|_, _| say("-")), &store);
    assert!(r.hub.adopt(&records(&store, &key()), &at).is_empty());
    assert!(r.for_main().is_empty(), "told once");
}
