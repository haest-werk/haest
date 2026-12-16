//! T168: a Bash call that yields (T93) stays the model's call. A host that
//! settles once nothing is due (print mode) waits for it: the model ends
//! its turn to wait, gets no quiet nudge, and the call's exit notice runs
//! the next turn.

use std::{path::Path, sync::Arc, time::Duration};

use haest_core::{
    ChildEnv, Message, ToolContext, WorkspaceMode,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_session::{Hub, Input, start};
use haest_settings::{BuiltinTools, Settings, TimeoutSettings};
use haest_workspace::RealWorkspace;
use serde_json::json;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// A conversation in `dir` on `model`, a Muse one (a model the quiet nudge
/// is on for), with real Bash whose calls yield at 300 ms; `durable` turns or
/// not. Built as print mode builds it: it settles once nothing is due.
async fn print_mode(dir: &Path, model: &ScriptedProvider, durable: bool) -> Runtime<Arc<Recorded>> {
    let settings = Settings {
        model_spec: "openrouter:meta/muse-ember".into(),
        durable,
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        timeouts: TimeoutSettings {
            bash_yield: Some(Duration::from_millis(300)),
            ..TimeoutSettings::default()
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    let opts = BuildOptions {
        settles_when_idle: true,
        ..BuildOptions::default()
    };
    let ui = Arc::new(Recorded::default());
    build(inputs, ui, Deny, opts).await.unwrap()
}

/// What the model was handed last in `messages`: the text of a user
/// message the loop did not write (a quiet nudge is the loop's).
fn handed(messages: &[Message]) -> Option<&str> {
    match messages.last() {
        Some(Message::User(u)) if u.nudge.is_none() => Some(&u.content),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn print_mode_waits_for_a_yielded_call_and_its_exit_notice_runs_the_next_turn() {
    let modes: &[bool] = if cfg!(feature = "durable") {
        &[false, true]
    } else {
        &[false]
    };
    for &durable in modes {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(tmp.path()).unwrap();
        let slow = json!({"command": "sleep 2; echo yielded-marker", "timeout": 60_000});
        let model = ScriptedProvider::new([
            tool_answer(&[("call-1", "Bash", slow)]),
            text_answer("I'll wait for the job-exit notification."),
            text_answer(""),
            text_answer("It printed yielded-marker."),
            text_answer(""),
        ]);
        let rt = print_mode(&dir, &model, durable).await;
        let session = start(rt, Hub::new("s"));
        let end = session.turn(Input::human("build it")).await.unwrap();
        assert!(end.error.is_none(), "durable {durable}: {end:?}");
        let settled = tokio::time::timeout(Duration::from_secs(30), session.settled()).await;
        settled.expect("the run settles once the job's end is handled");

        let asked = model.requests();
        // The bash call, the answer that waits, then the job's exit notice:
        // no quiet nudge between them, and the notice is a turn of its own.
        let third = asked.get(2).and_then(|r| handed(&r.messages));
        assert!(
            third.is_some_and(|t| t.contains("yielded-marker")),
            "durable {durable}: the third request was not the exit notice ({} requests): {third:?}",
            asked.len()
        );
        session.close().await;
    }
}

/// T168: a job's start message names TaskStop exactly when main can call
/// it: a model sent to a tool it does not have gives up.
#[tokio::test(flavor = "multi_thread")]
async fn a_jobs_start_message_names_task_stop_exactly_when_main_can_call_it() {
    for agents in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(tmp.path()).unwrap();
        let settings = Settings {
            agents,
            approvals: false,
            workspace: WorkspaceMode::Real,
            tools: BuiltinTools {
                bash: true,
                ..BuiltinTools::NONE
            },
            data_dir: dir.join("data"),
            ..Settings::bare(&dir, &dir)
        };
        let model = ScriptedProvider::new([]);
        let path = std::env::var("PATH").unwrap_or_default();
        let world = World::disk(ChildEnv::new([("PATH", path)]));
        let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
        let ui = Arc::new(Recorded::default());
        let rt = build(inputs, ui, Deny, BuildOptions::default())
            .await
            .unwrap();
        let tools = rt.agent().deps().tools().callable();
        let offered = tools.iter().any(|t| t.name() == "TaskStop");
        let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
        let ctx = ToolContext::new(&dir, RealWorkspace::new(std::env::vars().collect()));
        let start = json!({"command": "sleep 30", "run_in_background": true});
        let out = bash.execute(start.as_object().unwrap().clone(), &ctx).await;
        let out = out.unwrap();
        assert_eq!(
            out.content.contains("TaskStop"),
            offered,
            "agents {agents}: {}",
            out.content
        );
        rt.jobs().unwrap().kill_all();
        rt.shut_down().await;
    }
}
