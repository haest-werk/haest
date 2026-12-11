//! How a host shows a call: the tool's own kind and canonical input, told
//! once per call, before the answer that holds the call.

use super::*;
use crate::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, ToolRef};

/// Calls its input `v` and shows it as `value`, under a kind of its own.
struct Shown;

#[async_trait]
impl Tool for Shown {
    fn name(&self) -> &str {
        "Shown"
    }
    fn description(&self) -> String {
        "Shown".into()
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.shown"
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        input
            .get("v")
            .map(|v| JsonMap::from_iter([("value".to_string(), v.clone())]))
            .unwrap_or_default()
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("ok"))
    }
}

fn shown(events: &[LoopEvent]) -> Vec<(&str, &str, &JsonMap)> {
    events
        .iter()
        .filter_map(|e| match e {
            LoopEvent::ToolCallShown {
                id,
                kind,
                canonical,
            } => Some((id.as_str(), kind.as_str(), canonical)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_call_is_shown_as_its_tool_kind_and_canonical_input_before_its_answer() {
    let p = ScriptedProvider::new([
        tool_answer(&[("a", "Shown", json!({"v": 7}))]),
        text_answer("done"),
    ]);
    let opts = Opts {
        tools: Some(vec![ToolRef::new(Shown)]),
        ..Opts::default()
    };
    let (mut agent, _) = agent_with(&p, opts);
    let events = collect(&mut agent, "go").await;

    let told = shown(&events);
    assert_eq!(told.len(), 1, "one view per call: {told:?}");
    assert_eq!(told[0].0, "a");
    assert_eq!(told[0].1, "test.shown");
    assert_eq!(told[0].2.get("value"), Some(&json!(7)));
    let at = |k: &str| events.iter().position(|e| kind(e) == k).unwrap();
    assert!(at("tool_call_shown") < at("assistant"));
}

#[tokio::test]
async fn a_call_of_no_tool_is_shown_unknown_with_the_input_as_given() {
    let p = ScriptedProvider::new([
        tool_answer(&[("a", "Nope", json!({"x": 1}))]),
        text_answer("done"),
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let events = collect(&mut agent, "go").await;

    let told = shown(&events);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].1, "agent.unknown");
    assert_eq!(told[0].2.get("x"), Some(&json!(1)));
}

#[tokio::test]
async fn a_text_answer_shows_no_call() {
    let p = ScriptedProvider::new([text_answer("hi")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let events = collect(&mut agent, "go").await;
    assert!(shown(&events).is_empty());
}
