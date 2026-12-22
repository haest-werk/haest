//! T192's acceptance tests (PLAN D109): automations in a whole
//! conversation, with a real shell and a scripted model.

#[cfg(feature = "durable")]
mod kept;

use std::{path::Path, sync::Arc, time::Duration};

use haest_core::{
    ChildEnv, LoopEvent, Message, StopReason, WorkspaceMode,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_session::Driven;
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

type Rt = Runtime<Arc<Recorded>>;

fn settings(dir: &Path) -> Settings {
    Settings {
        model_spec: "anthropic:claude-haiku-5-5".into(),
        approvals: false,
        automations: true,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    }
}

async fn built(settings: Settings, opts: BuildOptions, model: &ScriptedProvider) -> Rt {
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    build(inputs, Arc::new(Recorded::default()), Deny, opts)
        .await
        .unwrap()
}

/// What the model was told of its call of `tool` with `input`, in a turn of
/// its own: `model` answers it with text next.
async fn called(rt: &mut Rt, model: &ScriptedProvider, text: &str) -> String {
    let end = rt.human_turn(text, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    format!("{:?}", model.requests().last().unwrap().messages.last())
}

fn create(rule: Value) -> haest_core::AssistantMessage {
    tool_answer(&[("c", "AutomationCreate", rule)])
}

/// A conversation in which the model made `rule`, and what it was told.
async fn made(settings: Settings, rule: Value, then: &[&str]) -> (Rt, ScriptedProvider, String) {
    let mut answers = vec![create(rule), text_answer("Made it.")];
    answers.extend(then.iter().copied().map(text_answer));
    let model = ScriptedProvider::new(answers);
    let mut rt = built(settings, BuildOptions::default(), &model).await;
    let told = called(&mut rt, &model, "tell me when it is red").await;
    (rt, model, told)
}

/// Until `there` answers; ten seconds at most.
async fn soon<T>(what: &str, mut there: impl FnMut() -> Option<T>) -> T {
    for _ in 0..1000 {
        if let Some(found) = there() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// The turn an automation starts, and what the model read in it.
async fn woken(rt: &mut Rt, model: &ScriptedProvider) -> String {
    let input = soon("a turn", || rt.next_agent_turn()).await;
    let end = rt.run(input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    let requests = model.requests();
    let sent = &requests.last().unwrap().messages;
    // What waited together is one turn, a message each.
    let new = (sent.iter().rev()).take_while(|m| matches!(m, Message::User(_)));
    format!("{:?}", new.collect::<Vec<_>>())
}

/// The log of `rule`, once it says `what`.
async fn logged(rt: &mut Rt, rule: &str, what: &str) -> String {
    for _ in 0..500 {
        let log = typed(rt, &format!("/automations log {rule}")).await;
        if log.contains(what) {
            return log;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never logged: {what}");
}

async fn typed(rt: &mut Rt, line: &str) -> String {
    let before = (rt.ui().infos().len(), rt.ui().warnings().len());
    rt.slash(line, &CancellationToken::new()).await;
    let (infos, warnings) = (rt.ui().infos(), rt.ui().warnings());
    [&infos[before.0..], &warnings[before.1..]]
        .concat()
        .join("\n")
}

fn red_ci() -> Value {
    json!({
        "name": "red-ci",
        "description": "PR 412 goes in today",
        "on": { "poll": { "run": "echo '[{\"name\":\"lint\",\"bucket\":\"fail\"}]'", "every": "1m" } },
        "if": "event.json.exists(c, c.bucket == 'fail')",
        "steps": [{ "uses": "prompt", "with": { "prompt": "CI is red. Fix it." } }],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_the_model_made_wakes_it_with_what_it_read() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, told) = made(settings(dir.path()), red_ci(), &["Fixed."]).await;
    assert!(told.contains("Automation red-ci is armed"), "{told}");
    assert!(told.contains("ends with it"), "not durable: {told}");

    let read = woken(&mut rt, &model).await;
    for part in [
        "CI is red. Fix it.",
        "PR 412 goes in today",
        "lint",
        "not a new message",
    ] {
        assert!(read.contains(part), "{part}: {read}");
    }
    assert!(rt.next_agent_turn().is_none(), "it fired once");
    let listed = logged(&mut rt, "red-ci", "run 1 ended: success").await;
    assert!(listed.contains("fired: run 1"), "{listed}");
    rt.shut_down().await;
}

/// The steps before the prompt work alone, and one of them can end it.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_s_commands_hand_on_what_they_found() {
    let dir = tempfile::tempdir().unwrap();
    let rule = json!({
        "name": "pr",
        "on": { "workflow_dispatch": { "inputs": { "state": { "required": true } } } },
        "steps": [
            { "id": "pr", "run": "echo \"{\\\"state\\\": \\\"$STATE\\\"}\"", "env": { "STATE": "${{ inputs.state }}" } },
            { "if": "steps.pr.outputs.json.state == 'MERGED'", "uses": "exit", "with": { "status": "warning", "message": "merged already" } },
            { "uses": "prompt", "with": { "prompt": "Merge it." } },
        ],
    });
    let (mut rt, model, _) = made(settings(dir.path()), rule, &["Merged."]).await;
    let refused = typed(&mut rt, "/automations run pr").await;
    assert!(refused.contains("state"), "{refused}");
    typed(&mut rt, "/automations run pr state=MERGED").await;
    let warned = soon("a warning", || {
        rt.ui()
            .warnings()
            .last()
            .cloned()
            .filter(|w| w.contains("merged already"))
    })
    .await;
    assert!(
        warned.contains("Automation pr stopped with a warning"),
        "{warned}"
    );
    assert!(rt.next_agent_turn().is_none(), "nothing to do");

    typed(&mut rt, "/automations run pr state=OPEN").await;
    let read = woken(&mut rt, &model).await;
    assert!(
        read.contains("Merge it.") && read.contains("OPEN"),
        "{read}"
    );
    rt.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_the_human_refuses_arms_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut rule = red_ci();
    rule["on"]["poll"]["run"] = "rm -rf build".into();
    let asked = Settings {
        approvals: true,
        ..settings(dir.path())
    };
    let (rt, _, told) = made(asked, rule, &[]).await;
    assert!(!told.contains("is armed"), "{told}");
    assert!(!rt.automations.as_ref().unwrap().can_wake());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_runs_no_command_where_the_model_has_no_shell() {
    let dir = tempfile::tempdir().unwrap();
    let no_bash = Settings {
        tools: BuiltinTools::NONE,
        ..settings(dir.path())
    };
    let (rt, _, told) = made(no_bash, red_ci(), &[]).await;
    assert!(told.contains("has no Bash"), "{told}");
    assert!(!rt.automations.as_ref().unwrap().can_wake());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_tried_out_says_what_it_would_do_and_is_not_armed() {
    let dir = tempfile::tempdir().unwrap();
    let mut rule = red_ci();
    rule["dry_run"] = true.into();
    let (rt, _, told) = made(settings(dir.path()), rule, &[]).await;
    assert!(told.contains("It would fire now."), "{told}");
    assert!(told.contains("lint"), "{told}");
    assert!(!rt.automations.as_ref().unwrap().can_wake());

    let mut wrong = red_ci();
    wrong["if"] = "event.jsn == 1".into();
    wrong["steps"][0]["uses"] = "promt".into();
    let (rt, _, told) = made(settings(dir.path()), wrong, &[]).await;
    assert!(told.contains("nothing was armed"), "{told}");
    assert!(
        told.contains("jsn") && told.contains("promt"),
        "every mistake: {told}"
    );
    drop(rt);
}

/// A host that ends when it is idle (`-p`) waits only for a rule that says
/// so.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_rule_that_holds_keeps_a_host_waiting() {
    let dir = tempfile::tempdir().unwrap();
    for hold in [false, true] {
        let mut rule = red_ci();
        rule["name"] = "waits".into();
        rule["on"] = json!("workflow_dispatch");
        rule.as_object_mut().unwrap().remove("if");
        rule["hold"] = hold.into();
        let model = ScriptedProvider::new([create(rule), text_answer("Made it.")]);
        let print = BuildOptions {
            settles_when_idle: true,
            ..BuildOptions::default()
        };
        let mut rt = built(settings(dir.path()), print, &model).await;
        let told = called(&mut rt, &model, "x").await;
        assert_eq!(told.contains("NOTE: this haest ends"), !hold, "{told}");
        assert_eq!(Driven::expecting(&rt), hold);
        typed(&mut rt, "/automations pause waits").await;
        assert!(!Driven::expecting(&rt), "a paused one never fires");
        rt.shut_down().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_human_reads_pauses_and_stops_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut rule = red_ci();
    rule["on"] = json!("workflow_dispatch");
    rule.as_object_mut().unwrap().remove("if");
    let (mut rt, _, _) = made(settings(dir.path()), rule, &[]).await;
    let listed = typed(&mut rt, "/automations").await;
    assert!(
        listed.contains("- red-ci (armed, never fired): PR 412"),
        "{listed}"
    );
    let shown = typed(&mut rt, "/automations show red-ci").await;
    assert!(shown.contains("prompt: \"CI is red. Fix it.\""), "{shown}");
    assert!(
        typed(&mut rt, "/automations pause red-ci")
            .await
            .contains("is paused")
    );
    assert!(typed(&mut rt, "/automations").await.contains("(paused"));
    assert!(
        typed(&mut rt, "/automations resume red-ci")
            .await
            .contains("goes on")
    );
    assert!(
        typed(&mut rt, "/automations stop nope")
            .await
            .contains("No automation nope")
    );
    assert!(typed(&mut rt, "/automations dance").await.contains("Usage"));
    assert!(
        typed(&mut rt, "/automations stop red-ci")
            .await
            .contains("Stopped")
    );
    assert!(
        typed(&mut rt, "/automations")
            .await
            .contains("No automations")
    );
    rt.shut_down().await;
}

/// A background job's lines are a rule's events.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_follows_a_background_job() {
    let dir = tempfile::tempdir().unwrap();
    let start = json!({ "command": "sleep 1; echo ready; echo 'ERROR: port in use'", "description": "server", "run_in_background": true });
    let rule = json!({
        "name": "server",
        "on": { "job": { "id": "b1", "types": ["line"] } },
        "if": "event.line.startsWith('ERROR')",
        "steps": [{ "uses": "prompt", "with": { "prompt": "The server failed." } }],
    });
    let model = ScriptedProvider::new([
        tool_answer(&[("b", "Bash", start)]),
        create(rule),
        text_answer("Watching."),
        text_answer("Seen."),
        text_answer("Seen."),
    ]);
    let mut rt = built(settings(dir.path()), BuildOptions::default(), &model).await;
    called(&mut rt, &model, "start it").await;
    let read = woken(&mut rt, &model).await;
    let read = if read.contains("The server failed.") {
        read
    } else {
        woken(&mut rt, &model).await
    };
    assert!(read.contains("port in use"), "{read}");
    rt.shut_down().await;
}

/// Off, nothing of it is there, and `/automations` says why.
#[tokio::test(flavor = "multi_thread")]
async fn off_it_offers_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let off = Settings {
        automations: false,
        ..settings(dir.path())
    };
    let mut rt = built(off, BuildOptions::default(), &ScriptedProvider::new([])).await;
    let tools = rt.agent().deps().tools().tools();
    assert!(tools.iter().all(|t| !t.name().starts_with("Automation")));
    assert!(
        typed(&mut rt, "/automations")
            .await
            .contains("Automations are off")
    );
}
