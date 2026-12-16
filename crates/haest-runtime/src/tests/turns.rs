//! A host's turns and its end, through the runtime's own methods: what the
//! inbox's gate holds rides in with the human's next turn ([`held`]), a
//! tool with side effects starts with its call in the session file
//! ([`session_file`]), each message's event names its number in the file
//! ([`numbered`]), shut_down leaves nothing running, and the cache setting
//! reaches the model call.

mod held;
mod numbered;
mod session_file;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{ChildEnv, LoopEvent, WorkspaceMode, fs::MemFs, tool::ToolContext};
use haest_providers::http::{HttpClient, HttpError, Request, Response};
use haest_settings::{BuiltinTools, Settings};
use haest_workspace::RealFs;
use serde_json::json;

use super::{hardcoded, openrouter_key};
use crate::{
    BuildOptions, RuntimeInputs, ShutDown, World, build, list_sessions,
    testkit::{Deny, Recorded},
};

/// A model API that refuses every call and keeps each request's body.
#[derive(Default)]
struct Refusing(Mutex<Vec<String>>);

#[async_trait]
impl HttpClient for Refusing {
    async fn send(&self, req: Request) -> Result<Response, HttpError> {
        let body = String::from_utf8_lossy(&req.body).into_owned();
        self.0.lock().unwrap().push(body);
        let refused = json!({"error": {"message": "refused"}});
        Ok(Response::new(400, "").with_json(&refused))
    }
}

#[tokio::test]
async fn shut_down_leaves_no_job_running_and_the_session_on_disk() {
    let dir = std::env::temp_dir().join(format!("haest-shut-down-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let settings = Settings {
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir.clone(), dir.clone())
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let child_env = ChildEnv::new([("PATH", path)]);
    let inputs = RuntimeInputs::new(settings, World::disk(child_env)).with_keys(openrouter_key());
    let rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let jobs = rt
        .jobs()
        .cloned()
        .expect("Bash in the real workspace leaves jobs");
    let workspace = rt.agent().deps().shared().workspace().clone();
    let ctx = ToolContext::new(dir.clone(), workspace);
    jobs.start(haest_tools::NewJob::new("sleep 30"), &ctx)
        .unwrap();

    let stopped = rt.shut_down().await;
    assert_eq!(
        stopped,
        ShutDown {
            subagents: 0,
            jobs: 1,
            released: 0,
            suspended: 0,
            programs: 0,
            suspended_programs: 0,
        }
    );
    assert!(jobs.running().is_empty(), "the job is gone");
    let saved = list_sessions(&RealFs, &dir.join("data/sessions")).await;
    assert_eq!(saved.len(), 1, "the session is on disk");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The `[cache]` setting and the session id reach the wire: an hour on the
/// system prompt of an Anthropic model on OpenRouter, none on the newest
/// message, the session id as its sticky-routing `session_id`.
#[tokio::test]
async fn the_cache_setting_and_the_session_id_reach_the_model_call() {
    let api = Arc::new(Refusing::default());
    let settings = Settings {
        cache: haest_settings::CacheSettings {
            system: haest_settings::BreakpointTtl::OneHour,
            history: haest_settings::BreakpointTtl::Off,
            ..Default::default()
        },
        ..hardcoded()
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(openrouter_key())
        .with_http(api.clone());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let _ = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    let sent = api.0.lock().unwrap().clone();
    let body: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(body["session_id"], json!(rt.session_id()));
    let system = &body["messages"][0]["content"][0];
    assert_eq!(
        system["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
    let newest = body["messages"].as_array().unwrap().last().unwrap();
    assert!(!newest.to_string().contains("cache_control"), "{newest}");
}
