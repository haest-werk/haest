//! With durable turns on, a rule is in the session file: a resume goes on
//! with it, `-p` leaves it for the next one, `/clear` ends it.

use super::*;
use crate::Resume;

fn durable(dir: &Path) -> Settings {
    Settings {
        durable: true,
        ..settings(dir)
    }
}

/// A session in `dir` that made a rule and ended: its id.
async fn left(dir: &Path) -> String {
    let mut rule = red_ci();
    rule["on"] = json!("workflow_dispatch");
    rule.as_object_mut().unwrap().remove("if");
    let (rt, _, told) = made(durable(dir), rule, &[]).await;
    assert!(
        told.contains("a resume of this session brings it back"),
        "{told}"
    );
    let id = rt.session_id();
    rt.shut_down().await;
    id
}

async fn resumed(settings: Settings, id: String, print: bool) -> (Rt, ScriptedProvider) {
    let model = ScriptedProvider::new([text_answer("Fixed.")]);
    let opts = BuildOptions {
        resume: Resume::Id(id),
        settles_when_idle: print,
        ..BuildOptions::default()
    };
    (built(settings, opts, &model).await, model)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_goes_on_with_the_rules() {
    let dir = tempfile::tempdir().unwrap();
    let id = left(dir.path()).await;

    let (mut rt, _) = resumed(durable(dir.path()), id.clone(), true).await;
    let told = rt.ui().infos().join("\n");
    assert!(told.contains("kept 1 automation(s) (red-ci)"), "{told}");
    assert!(
        typed(&mut rt, "/automations")
            .await
            .contains("No automations")
    );
    rt.shut_down().await;
    drop(rt);

    let off = Settings {
        automations: false,
        ..durable(dir.path())
    };
    let (rt, _) = resumed(off, id.clone(), false).await;
    let told = rt.ui().warnings().join("\n");
    assert!(told.contains("automations are off now"), "{told}");
    rt.shut_down().await;
    drop(rt);

    let (mut rt, model) = resumed(durable(dir.path()), id, false).await;
    let told = rt.ui().infos().join("\n");
    assert!(told.contains("Automation red-ci goes on"), "{told}");
    typed(&mut rt, "/automations run red-ci").await;
    let read = woken(&mut rt, &model).await;
    assert!(read.contains("PR 412 goes in today"), "{read}");
    rt.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cleared_conversation_s_rules_are_over() {
    let dir = tempfile::tempdir().unwrap();
    let id = left(dir.path()).await;
    let (mut rt, _) = resumed(durable(dir.path()), id.clone(), false).await;
    let said = typed(&mut rt, "/clear").await;
    assert!(said.contains("Stopped 1 automation(s)"), "{said}");
    assert!(
        typed(&mut rt, "/automations")
            .await
            .contains("No automations")
    );
    rt.shut_down().await;
    drop(rt);

    let (mut rt, _) = resumed(durable(dir.path()), id, false).await;
    assert!(
        typed(&mut rt, "/automations")
            .await
            .contains("No automations")
    );
    rt.shut_down().await;
}

/// What a rule cost today counts after a resume too.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_knows_what_a_rule_cost_today() {
    let dir = tempfile::tempdir().unwrap();
    let with = json!({ "prompt": "Look.", "max-daily-usd": 0.5 });
    let rule = json!({
        "name": "dear",
        "on": "workflow_dispatch",
        "steps": [{ "uses": "prompt", "with": with }],
    });
    let (mut rt, model, _) = made(durable(dir.path()), rule, &[]).await;
    let mut answer = text_answer("Looked.");
    answer.usage = haest_core::Usage::default().with_cost_usd(1.0);
    model.push(answer);
    typed(&mut rt, "/automations run dear").await;
    woken(&mut rt, &model).await;
    logged(&mut rt, "dear", "run 1 ended: success").await;
    let id = rt.session_id();
    rt.shut_down().await;
    drop(rt);

    let (mut rt, _) = resumed(durable(dir.path()), id, false).await;
    typed(&mut rt, "/automations run dear").await;
    let log = logged(&mut rt, "dear", "run 2 ended").await;
    assert!(log.contains("as much as `max-daily-usd` lets it"), "{log}");
    rt.shut_down().await;
}
