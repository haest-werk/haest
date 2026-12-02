//! A plan leaves plan mode only with the human's approval: `ExitPlanMode`
//! is offered while plan mode is on, the human reads the plan whole, and an
//! approved plan turns plan mode off (the host's toggle hears it).

use std::sync::{Arc, Mutex};

use haest_core::{
    ToolRef,
    tool::{ToolOutput, input},
    workspace::WorkspaceMode,
};
use serde_json::json;

use crate::{ApprovalDecision, CommandOutcome, EXIT_PLAN_TOOL, Mods, PlanMod, testing::*};

const PLAN: &str = "1. Change the parser\n2. Run the tests";

/// Plan mode on, under `ui`; what its listener heard.
async fn planning(ui: Arc<TestUi>) -> (Arc<PlanMod>, Mods, Arc<Mutex<Vec<bool>>>) {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let plan = PlanMod::new().with_listener({
        let heard = heard.clone();
        move |on| heard.lock().unwrap().push(on)
    });
    let plan = Arc::new(plan);
    let mods = Mods::new(env(ui, WorkspaceMode::Real), [plan.clone()]);
    assert_eq!(mods.command("plan", "").await, CommandOutcome::Handled);
    (plan, mods, heard)
}

/// `ExitPlanMode` called with the plan, through every mod's hooks.
async fn hand_in(mods: Mods) -> Result<ToolOutput, haest_core::ToolError> {
    let tools = wrapped(mods, Vec::<ToolRef>::new());
    let exit = find(&tools, EXIT_PLAN_TOOL);
    exit.execute(input(json!({"plan": PLAN})).unwrap(), &ctx())
        .await
}

#[tokio::test]
async fn exit_plan_mode_is_offered_only_while_plan_mode_is_on() {
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Real), [PlanMod::new()]);
    let offered = |mods: &Mods| names(&wrapped(mods.clone(), Vec::<ToolRef>::new()));
    assert!(!offered(&mods).contains(&EXIT_PLAN_TOOL.to_string()));
    mods.command("plan", "").await;
    assert!(offered(&mods).contains(&EXIT_PLAN_TOOL.to_string()));
    mods.command("plan", "off").await;
    assert!(!offered(&mods).contains(&EXIT_PLAN_TOOL.to_string()));
}

#[tokio::test]
async fn an_approved_plan_turns_plan_mode_off_and_the_human_read_it_whole() {
    let ui = TestUi::answering([ApprovalDecision::Allow]);
    let (plan, mods, heard) = planning(ui.clone()).await;

    let out = hand_in(mods).await.unwrap();

    assert!(!out.is_error, "{out:?}");
    assert!(!plan.is_on(), "approved: plan mode is off");
    assert_eq!(*heard.lock().unwrap(), [true, false], "the toggle heard it");
    let asks = ui.asks();
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!(
        (asks[0].tool_name.as_str(), asks[0].input_preview.as_str()),
        (EXIT_PLAN_TOOL, PLAN)
    );
}

#[tokio::test]
async fn a_plan_the_human_does_not_approve_keeps_plan_mode_on() {
    let (plan, mods, heard) = planning(TestUi::answering([ApprovalDecision::Deny])).await;

    let refused = hand_in(mods).await;

    assert!(refused.is_err(), "{refused:?}");
    assert!(plan.is_on(), "not approved: still planning");
    assert_eq!(*heard.lock().unwrap(), [true]);
}
