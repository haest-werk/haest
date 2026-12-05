//! A durable run on a provider that numbers its calls per answer (`call_0`
//! in every one), as an editor sees it: haest makes each id its own, and
//! the editor is told each call once, under the id it ends under.

use std::collections::HashMap;

use serde_json::json;

use super::*;

/// A Bash call under the id `call_0`, as every answer of such a provider
/// numbers its first call.
fn call_0(command: &str) -> Reply {
    let input = json!({"command": command, "description": command});
    Reply::ToolWithId("call_0".into(), "Bash".into(), input)
}

/// Each call's status once every update in `seen` is applied, in order: a
/// `tool_call` starts it (pending is the protocol's default, left off the
/// wire), an update with a status moves it. Panics on a call told twice.
fn last_status(seen: &[Seen]) -> HashMap<String, String> {
    let mut calls = HashMap::new();
    for s in seen {
        let Seen::Update(u, _) = s else { continue };
        let id = u["toolCallId"].as_str().unwrap_or_default().to_string();
        let status = u["status"].as_str();
        match kind(s) {
            "tool_call" => {
                let told = calls.insert(id.clone(), status.unwrap_or("pending").to_string());
                assert!(told.is_none(), "{id} told twice: {seen:#?}");
            }
            "tool_call_update" => {
                let call = calls.get_mut(&id);
                let call = call.unwrap_or_else(|| panic!("{id} updated, never told: {seen:#?}"));
                if let Some(status) = status {
                    *call = status.to_string();
                }
            }
            _ => {}
        }
    }
    calls
}

/// Two answers that each call `call_0`, then the answer: two calls told,
/// each once, each ended, each ask on its own call.
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_run_tells_each_call_once_under_the_id_it_ends_under() {
    two_calls_under_one_id("acp-call-ids-durable", &[BASH, &["--durable"]].concat()).await;
}

/// The same in a plain run: every run gives a repeated id one of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_plain_run_tells_each_call_once_under_the_id_it_ends_under() {
    two_calls_under_one_id("acp-call-ids-plain", BASH).await;
}

/// `haest acp` with `flags`, two answers that each call `call_0`, then the
/// answer: two calls told, each once, each ended, each ask on its own call.
async fn two_calls_under_one_id(home: &str, flags: &[&str]) {
    let home = Home::new(home);
    let replies = [call_0("echo one"), call_0("echo two")];
    let model = FakeModel::new(replies.into_iter().chain([Reply::Text("both ran".into())]));
    home.serve(&model);

    with_haest(&home, flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, v1(), "run both").await?;
        let calls = last_status(&seen);
        assert_eq!(calls.len(), 2, "{seen:#?}");
        for (id, status) in &calls {
            assert!(
                status == "completed" || status == "failed",
                "{id} ended {status}: {seen:#?}"
            );
        }
        for s in &seen {
            if let Seen::Asked(ask) = s {
                let on = ask["toolCall"]["toolCallId"].as_str().unwrap_or_default();
                assert!(calls.contains_key(on), "an ask on {on}: {seen:#?}");
            }
        }
        assert_eq!(said(&seen), "both ran");
        Ok(())
    })
    .await;
}
