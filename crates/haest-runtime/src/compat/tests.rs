use std::path::PathBuf;

use async_trait::async_trait;
use haest_core::{
    JsonMap, Tool, ToolContext, ToolError, ToolOutput, ToolRef, Tools,
    catalog::ModelInfo,
    context::{PromptInputs, PromptSections},
    deferred_tools::DeferMode,
};
use haest_settings::CompatMode;
use haest_tools::DeferredTools;
use serde_json::{Value, json};

use super::{CLAUDE_CODE_IDENTITY, CLAUDE_CODE_VERSION, Compat, tool_names, tools};

mod deferral;
mod prompt_tests;
mod tool_tests;

#[derive(Debug)]
struct Fake {
    name: &'static str,
    description: &'static str,
    parameters: Value,
    guide: Option<&'static str>,
}

#[async_trait]
impl Tool for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn description(&self) -> String {
        self.description.into()
    }
    fn prompt_guide(&self) -> Option<String> {
        self.guide.map(Into::into)
    }
    fn parameters(&self) -> Value {
        self.parameters.clone()
    }
    fn kind(&self) -> &str {
        "test.fake"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(""))
    }
}

fn fake(name: &'static str, parameters: Value) -> ToolRef {
    ToolRef::new(Fake {
        name,
        description: "haest's own",
        parameters,
        guide: None,
    })
}

fn props(names: &[&str]) -> Value {
    let properties: serde_json::Map<String, Value> = names
        .iter()
        .map(|name| {
            (
                (*name).to_owned(),
                json!({"type": "string", "description": name}),
            )
        })
        .collect();
    json!({"type": "object", "properties": properties, "required": []})
}

fn model(tier: &str, generation: f64) -> ModelInfo {
    ModelInfo::new("test:model", 1_000_000)
        .with_family("anthropic")
        .with_tier(tier)
        .with_generation(generation)
}

fn names(tools: &Tools) -> Vec<&str> {
    tools.iter().map(|t| t.name()).collect()
}

#[test]
fn the_snapshot_is_the_captured_version_and_order() {
    assert_eq!(super::snapshot().version, CLAUDE_CODE_VERSION);
    assert_eq!(
        tool_names(),
        [
            "Agent",
            "AskUserQuestion",
            "Bash",
            "CronCreate",
            "CronDelete",
            "CronList",
            "Edit",
            "Glob",
            "Grep",
            "ListAgents",
            "Monitor",
            "Read",
            "ReportFindings",
            "ScheduleWakeup",
            "SendMessage",
            "Skill",
            "TaskStop",
            "ToolSearch",
            "WebFetch",
            "WebSearch",
            "Workflow",
            "Write",
        ]
    );
}

#[test]
fn compat_needs_the_mode_and_a_snapshot_model() {
    let sonnet = model("sonnet", 5.5);
    assert!(Compat::new(CompatMode::Off, Some(&sonnet)).is_none());
    assert!(Compat::new(CompatMode::ClaudeCode, Some(&sonnet)).is_some());
    assert!(Compat::new(CompatMode::ClaudeCode, Some(&model("opus", 5.5))).is_none());
    assert!(Compat::new(CompatMode::ClaudeCode, Some(&model("sonnet", 5.7))).is_none());
    let other = ModelInfo::new("openrouter:openai/gpt-6.1", 1_000_000)
        .with_family("openai")
        .with_tier("sol")
        .with_generation(6.1);
    assert!(Compat::new(CompatMode::ClaudeCode, Some(&other)).is_none());
}
