//! T157: a background member cut off by a stop is taken on again by the
//! next process with the choice it started with: its record keeps whether
//! its system prompt leaves the instruction files out.

use std::sync::{Arc, Mutex};

use haest_core::{
    AssistantPart,
    run::{MemoryRunStore, RunStoreRef},
};
use serde_json::json;

use super::{
    super::{
        fake::OMITTED,
        support::{Script, now, say},
    },
    background_member_suspended_by, durable, key, records,
};
use crate::jobs::tests::until;

/// A member that hangs on its first model call, which it notes the system
/// prompt of.
fn hangs_noting(seen: &Arc<Mutex<Vec<String>>>) -> Script {
    let seen = seen.clone();
    Box::new(move |req, _| {
        seen.lock().unwrap().push(req.system.clone());
        Box::pin(std::future::pending::<Vec<AssistantPart>>())
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_taken_on_after_a_stop_keeps_its_choice() {
    for (omit, expected) in [(json!(true), true), (json!(false), false)] {
        let store = MemoryRunStore::new();
        let at = RunStoreRef::new(store.clone());
        let bg = json!({
            "description": "scout", "prompt": "find txt",
            "run_in_background": true, "omit_context": omit
        });
        background_member_suspended_by(&store, bg).await;

        // Another process, whose Agent call is never repeated: only the
        // record says what the member was started with.
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let r = durable(now(|_, _| say("ok")), hangs_noting(&seen), &store);
        assert_eq!(r.hub.adopt(&records(&store, &key()), &at), ["scout-1"]);
        until(5000, || !seen.lock().unwrap().is_empty()).await;
        let systems = seen.lock().unwrap().clone();
        assert_eq!(systems[0].contains(OMITTED), expected, "{systems:?}");
        r.hub.stop_all();
    }
}
