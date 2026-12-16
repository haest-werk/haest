//! T135: the quiet nudge in a plain (not durable) conversation on the real
//! disk: a background job the turn started, still running, keeps a text
//! reply from being the turn's real end, so a model opted in is not
//! nudged. The durable twin is `durable/jobs.rs`.

use std::{path::Path, sync::Arc};

use haest_core::{
    ChildEnv, LoopEvent, StopReason, WorkspaceMode,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// A plain conversation on a Muse model (every Muse row opts into the
/// quiet nudge, PLAN D101), real Bash with background jobs, in `dir`.
async fn built(dir: &Path, model: &ScriptedProvider) -> Runtime<Arc<Recorded>> {
    let settings = Settings {
        model_spec: "openrouter:meta/muse-ember".into(),
        durable: false,
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    let ui = Arc::new(Recorded::default());
    build(inputs, ui, Deny, BuildOptions::default())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_turns_job_still_running_keeps_the_nudge_away() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = std::fs::canonicalize(tmp.path()).unwrap();
    let start = json!({"command": "sleep 20", "run_in_background": true});
    let model = ScriptedProvider::new([
        tool_answer(&[("call-1", "Bash", start)]),
        text_answer("Started; I'll look once it ends."),
        text_answer(""),
    ]);
    let mut rt = built(&dir, &model).await;
    let mut guards = Vec::new();
    let end = rt
        .human_turn("start it", &mut |ev: LoopEvent| {
            if let LoopEvent::Guard { text } = ev {
                guards.push(text);
            }
        })
        .await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(rt.jobs().unwrap().running().len(), 1, "the job still runs");
    assert_eq!(model.requests().len(), 2, "nudged: {guards:?}");
    assert!(guards.is_empty(), "{guards:?}");
    rt.jobs().unwrap().kill_all();
    rt.shut_down().await;
}

/// The user's own opt-in and opt-out (`[quiet_nudge]`, PLAN D103) over
/// the model's: by default an opted-in model (Muse) is nudged and any
/// other is not (T171); `include` opts a model in; `exclude` opts one out,
/// whatever `include` or the model says.
#[tokio::test]
async fn the_quiet_nudge_table_says_which_models_are_nudged() {
    use haest_settings::QuietNudge;

    let muse = "openrouter:meta/muse-ember";
    let claude = "anthropic:claude-haiku-5-5";
    let none = QuietNudge::default;
    let cases = [
        ("default, the model opts in", none(), muse, 2),
        ("default, the model does not", none(), claude, 1),
        ("included", none().with_include(["anthropic:*"]), claude, 2),
        ("excluded", none().with_exclude([muse]), muse, 1),
        (
            "included and excluded",
            none().with_include([claude]).with_exclude(["anthropic:*"]),
            claude,
            1,
        ),
    ];
    for (case, quiet_nudge, spec, requests) in cases {
        let settings = Settings {
            model_spec: spec.into(),
            quiet_nudge,
            ..Settings::bare("/w", "/h")
        };
        let model =
            ScriptedProvider::new([text_answer("Now I'll run the tests."), text_answer("")]);
        let world = World::files(haest_core::fs::MemFs::new());
        let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
        let ui = Arc::new(Recorded::default());
        let mut rt = build(inputs, ui, Deny, BuildOptions::default())
            .await
            .unwrap();
        let end = rt.human_turn("fix it", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn, "{case}: {end:?}");
        assert_eq!(model.requests().len(), requests, "{case}");
        rt.shut_down().await;
    }
}
