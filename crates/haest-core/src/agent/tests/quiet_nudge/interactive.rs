//! A reply right after a call that asked the human ([`Tool::interactive`])
//! asked and waits: no nudge. Only the last batch counts (T142, PLAN D101).

use async_trait::async_trait;
use serde_json::{Value, json};

use super::*;
use crate::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, ToolRef};

/// A dialog that opens in front of the human and returns at once: its
/// answer comes later, as the person's next input.
struct Dialog;

#[async_trait]
impl Tool for Dialog {
    fn name(&self) -> &str {
        "Dialog"
    }
    fn description(&self) -> String {
        "Opens a dialog".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.dialog"
    }
    fn interactive(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("the dialog is open"))
    }
}

/// The nudged test agent with Dialog and Echo.
fn with_dialog(p: &ScriptedProvider) -> Agent {
    let tools = vec![ToolRef::new(Dialog), echo_tool()];
    let opts = Opts {
        tools: Some(tools),
        ..Default::default()
    };
    let (mut agent, _) = agent_with(p, opts);
    agent.map_deps(|d| d.with_facts(Nudges));
    agent
}

/// A text reply right after the dialog opened is the question asked: the
/// turn ends on it, no nudge.
#[tokio::test]
async fn a_reply_right_after_an_interactive_call_is_not_nudged() {
    let p = ScriptedProvider::new([
        tool_answer(&[("d1", "Dialog", json!({}))]),
        text_answer("I opened a dialog: pick the branch there."),
        text_answer("unused"),
    ]);
    let mut agent = with_dialog(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 2);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// The dialog in a batch beside other calls still asked.
#[tokio::test]
async fn an_interactive_call_beside_others_in_the_last_batch_counts() {
    let p = ScriptedProvider::new([
        tool_answer(&[("e1", "Echo", json!({"v": 1})), ("d1", "Dialog", json!({}))]),
        text_answer("Asked you in the dialog."),
        text_answer("unused"),
    ]);
    let mut agent = with_dialog(&p);
    let mut events = Vec::new();
    let _ = agent.run("fix it", &mut events).await;

    assert_eq!(p.requests().len(), 2);
}

/// A dialog opened, more work, then a stop on a progress note: the last
/// batch asked nothing, so it is nudged.
#[tokio::test]
async fn an_interactive_call_then_more_work_then_a_text_stop_is_nudged() {
    let p = ScriptedProvider::new([
        tool_answer(&[("d1", "Dialog", json!({}))]),
        echo("e1", json!({"v": 1})),
        text_answer("Now I'll run the tests."),
        text_answer(""),
    ]);
    let mut agent = with_dialog(&p);
    let mut events = Vec::new();
    let _ = agent.run("fix it", &mut events).await;

    assert_eq!(p.requests().len(), 4);
    assert_eq!(guards(&events), [NUDGE]);
}

/// A dialog opened last turn asks nothing in this one: the person's input
/// stands between it and this turn's reply.
#[tokio::test]
async fn an_interactive_call_of_an_earlier_turn_does_not_count() {
    let p = ScriptedProvider::new([
        tool_answer(&[("d1", "Dialog", json!({}))]),
        text_answer("Pick one in the dialog."),
        text_answer("Done: main it is."),
        text_answer(""),
    ]);
    let mut agent = with_dialog(&p);
    let _ = agent.run("fix it", &mut Vec::new()).await;
    let mut events = Vec::new();
    let _ = agent.run("main", &mut events).await;

    assert_eq!(p.requests().len(), 4);
    assert_eq!(guards(&events), [NUDGE]);
}

/// A tool is not interactive unless it says so.
#[test]
fn a_tool_is_not_interactive_by_default() {
    assert!(!echo_tool().interactive());
    assert!(ToolRef::new(Dialog).interactive());
}
