//! A program's own calls are its caller's: a subagent's Code program
//! calls its tools as that subagent, so an ask on one of them names it, as
//! an ask on any of its calls does.

use std::{sync::Mutex, time::Duration};

use async_trait::async_trait;
use haest_core::{
    ToolRef, Tools,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};

use super::run_in;
use crate::{
    BackgroundCode, CodeTool,
    testkit::{MemWorkspace, ctx},
};

/// A tool that notes whose call each of its calls is: the subagent's id,
/// None for the conversation's own agent.
#[derive(Default)]
struct Whose(Mutex<Vec<Option<String>>>);

#[async_trait]
impl Tool for Whose {
    fn name(&self) -> &str {
        "Whose"
    }
    fn kind(&self) -> &str {
        "test.whose"
    }
    fn description(&self) -> String {
        "Says whose call it is.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.0
            .lock()
            .unwrap()
            .push(ctx.subagent().map(str::to_string));
        Ok(ToolOutput::text("ok"))
    }
}

/// A subagent's Code call, run in the foreground or, with `background`,
/// in the background until it ends: whose its program's call was.
async fn whose(background: Option<&BackgroundCode>) -> Vec<Option<String>> {
    let tool = std::sync::Arc::new(Whose::default());
    let tools = Tools::from_iter([ToolRef::from(tool.clone())]);
    let mut code = CodeTool::new(["Whose"], tools);
    let mut extra = json!({});
    if let Some(background) = background {
        code = code.with_background(background.clone());
        extra = json!({"run_in_background": true, "description": "whose"});
    }
    let ctx = ctx(MemWorkspace::from_files::<&str, &str>([]))
        .with_tool_call_id("call_0")
        .with_subagent("sub-1");
    let out = run_in(&code, "await tools.Whose({})", extra, &ctx).await;
    assert!(!out.is_error, "{}", out.content);
    if let Some(background) = background {
        let ended = tokio::time::timeout(Duration::from_secs(5), background.stopped());
        ended.await.expect("the program ends");
    }
    tool.0.lock().unwrap().clone()
}

#[tokio::test]
async fn a_subagents_program_calls_its_tools_as_that_subagent() {
    assert_eq!(whose(None).await, [Some("sub-1".to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_program_in_the_background_calls_its_tools_as_that_subagent() {
    let background = BackgroundCode::new(Duration::from_secs(60), |_| {});
    let said = whose(Some(&background)).await;
    assert_eq!(said, [Some("sub-1".to_string())]);
}
