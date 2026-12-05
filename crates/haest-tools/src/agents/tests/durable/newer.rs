//! An Agent call's records a newer haest wrote, with kinds of record this
//! haest does not know.

use haest_core::{
    ToolCall,
    run::{MemoryRunStore, RunStoreRef, ToolRecord},
    tool::ResumeCall,
};
use serde_json::json;

use super::{agent_call, durable, input, key, now, records, say};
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
