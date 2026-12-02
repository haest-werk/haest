//! A plan leaves plan mode only with the human's approval: `ExitPlanMode`
//! is offered while plan mode is on, the human reads the plan whole, and an
//! approved plan turns plan mode off (the host's toggle hears it).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    ToolRef,
    tool::{ToolOutput, input},
    workspace::WorkspaceMode,
};
use serde_json::json;

use crate::{
    ApprovalAnswer, ApprovalDecision, ApprovalGate, CommandOutcome, EXIT_PLAN_TOOL, ModEnv,
    ModTools, Mods, PlanMod, testing::*,
};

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

/// `ExitPlanMode` called with the plan, as the conversation's own agent
/// calls it, through every mod's hooks.
async fn hand_in(mods: Mods) -> Result<ToolOutput, haest_core::ToolError> {
    let tools = ModTools::wrap_main(&mods);
    let exit = find(&tools, EXIT_PLAN_TOOL);
    exit.execute(input(json!({"plan": PLAN})).unwrap(), &ctx())
        .await
}

#[tokio::test]
async fn exit_plan_mode_is_offered_only_while_plan_mode_is_on() {
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Real), [PlanMod::new()]);
    let offered = |mods: &Mods| names(&ModTools::wrap_main(mods));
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

/// A subagent's tools never hold `ExitPlanMode`: its plan is its parent's
/// to use, never one that turns the conversation's plan mode off.
#[tokio::test]
async fn a_subagent_is_never_offered_exit_plan_mode() {
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Real), [PlanMod::new()]);
    mods.command("plan", "").await;
    let subagent = names(&wrapped(mods.clone(), Vec::<ToolRef>::new()));
    assert!(
        !subagent.contains(&EXIT_PLAN_TOOL.to_string()),
        "{subagent:?}"
    );
    let main = names(&ModTools::wrap_main(&mods));
    assert!(main.contains(&EXIT_PLAN_TOOL.to_string()), "{main:?}");
}

/// An ALWAYS on a plan never ends a later round of plan mode: the human
/// approves the plan that ends each round, the same plan again included.
#[tokio::test]
async fn an_always_on_a_plan_never_ends_a_later_round() {
    let human = Human::answering([ApprovalAnswer::AllowAlways]);
    let gate = ApprovalGate::new(human.clone());
    let env = ModEnv::new(CWD, WorkspaceMode::Real, gate.mod_ui(|_| {}));
    let plan = Arc::new(PlanMod::new());
    let mods = Mods::new(env, [plan.clone()]);
    mods.command("plan", "").await;
    hand_in(mods.clone()).await.unwrap();
    assert!(!plan.is_on(), "the first round ended on the human's ALWAYS");

    mods.command("plan", "").await;
    let again = tokio::time::timeout(Duration::from_millis(200), hand_in(mods)).await;
    assert!(again.is_err(), "the same plan waits for the human again");
    assert!(plan.is_on());
    assert_eq!((human.prompts(), human.receipts()), (2, 0));
}
