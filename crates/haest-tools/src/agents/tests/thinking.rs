//! A subagent asks for the model's thinking text as the conversation does:
//! it runs on the parent's deps (PLAN.md D81).

use std::sync::{Arc, Mutex};

use haest_core::provider::ThinkingDisplay;
use serde_json::json;

use super::{
    caps,
    support::{Rig, now, say, spawns},
};

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_asks_for_the_thinking_display_the_conversation_set() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let mut r = Rig::new(
        spawns(json!({"description": "looker", "prompt": "p"}), "ok"),
        now(move |req, _| {
            seen.lock()
                .unwrap()
                .push((req.thinking_display, req.max_tokens));
            say("found it")
        }),
        caps(),
    );
    r.adjust(|d| {
        d.with_thinking_display(ThinkingDisplay::Summarized)
            .with_max_output_tokens(4096)
    });
    r.turn("go").await;
    assert_eq!(
        *asked.lock().unwrap(),
        [(ThinkingDisplay::Summarized, Some(4096))]
    );
}
