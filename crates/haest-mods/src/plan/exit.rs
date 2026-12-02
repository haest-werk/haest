//! How a plan leaves plan mode: the model hands it to `ExitPlanMode`
//! ([`ExitPlan`]), the human reads it and approves it or not ([`approve`]),
//! and an approved plan turns plan mode off. The tool is offered only while
//! plan mode is on.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use async_trait::async_trait;
use haest_core::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, req_str};
use serde_json::{Value, json};

use crate::{
    ApprovalDecision, ApprovalRequest,
    api::{Before, ModToolCall},
    env::ModEnv,
};

/// The tool a plan leaves plan mode by: Claude Code's name, so a host that
/// shows Claude Code's plan approval shows haest's too.
pub const EXIT_PLAN_TOOL: &str = "ExitPlanMode";

/// Told whenever plan mode turns on (`true`) or off (`false`).
pub(super) type PlanListener = Arc<dyn Fn(bool) + Send + Sync>;

/// Whether plan mode is on, and who hears when that changes: shared by the
/// mod and its tool.
#[derive(Default)]
pub(super) struct Switch {
    on: AtomicBool,
    /// How many times plan mode has turned on: an ALWAYS on one round's
    /// plan never ends a later round.
    rounds: AtomicU64,
    listener: Mutex<Option<PlanListener>>,
}

impl Switch {
    pub(super) fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// Which round of plan mode this is (1 for the first).
    fn round(&self) -> u64 {
        self.rounds.load(Ordering::SeqCst)
    }

    pub(super) fn has_listener(&self) -> bool {
        self.listener.lock().unwrap().is_some()
    }

    pub(super) fn listen(&self, f: PlanListener) {
        *self.listener.lock().unwrap() = Some(f);
    }

    /// Turn plan mode `on` or off, and tell the listener (with the lock
    /// released, so it may read the switch).
    pub(super) fn set(&self, on: bool) {
        let was = self.on.swap(on, Ordering::SeqCst);
        if on && !was {
            self.rounds.fetch_add(1, Ordering::SeqCst);
        }
        let heard = self.listener.lock().unwrap().clone();
        if let Some(f) = heard {
            f(on);
        }
    }
}

/// `ExitPlanMode`: the plan, for the human to approve. [`approve`] asks
/// before it runs; when it runs, the human approved, and plan mode is off.
pub(super) struct ExitPlan(pub(super) Arc<Switch>);

#[async_trait]
impl Tool for ExitPlan {
    fn name(&self) -> &str {
        EXIT_PLAN_TOOL
    }

    fn description(&self) -> String {
        "Hand the human your finished plan to approve. Only in plan mode, once the plan is complete: the goal, the files and why, the steps in order, the risks, how you will verify it. The human reads it whole; approved, plan mode turns off and every tool runs again. Not approved, keep planning and ask what to change.".into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "plan": {
                    "type": "string",
                    "description": "The plan, in Markdown, as the human should read it."
                }
            },
            "required": ["plan"],
            "additionalProperties": false
        })
    }

    fn kind(&self) -> &str {
        "plan.exit"
    }

    async fn execute(&self, input: JsonMap, _ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        req_str(&input, "plan")?;
        if !self.0.is_on() {
            return Ok(ToolOutput::error(
                "plan mode is not on: there is nothing to leave.",
            ));
        }
        self.0.set(false);
        Ok(ToolOutput::text(
            "The human approved the plan. Plan mode is off: every tool runs again. Carry out the plan now.",
        ))
    }
}

/// Before `ExitPlanMode` runs in plan mode: the human reads the plan and
/// approves it, whatever the approval settings say (leaving plan mode is
/// the human's call, never the model's). ALWAYS covers that same plan in
/// this round of plan mode only: a later `/plan` asks again, even for the
/// same plan.
/// Out of plan mode it passes: the tool says there is nothing to leave.
pub(super) async fn approve(
    switch: &Switch,
    call: &ModToolCall,
    ctx: &ToolContext,
    haest: &ModEnv,
) -> Before {
    if !switch.is_on() {
        return Before::Pass;
    }
    let plan = call.input.get("plan").and_then(Value::as_str);
    let plan = plan.unwrap_or_default().to_string();
    let mut req = ApprovalRequest::new(
        EXIT_PLAN_TOOL,
        "haest has a plan and wants to leave plan mode to carry it out",
    )
    .with_input_preview(plan.clone())
    .with_key(format!("plan mode round {}\n{plan}", switch.round()));
    if let Some(id) = ctx.tool_call_id() {
        req = req.with_tool_use_id(id);
    }
    match haest.ask(req, ctx.cancel()).await {
        ApprovalDecision::Allow => Before::Pass,
        _ => Before::Deny(
            "the human did not approve the plan: plan mode stays on. Ask what to change, then hand the plan in again.".into(),
        ),
    }
}
