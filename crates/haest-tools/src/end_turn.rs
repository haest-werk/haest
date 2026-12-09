use async_trait::async_trait;
use haest_core::{
    END_TURN, EndTurnStatus, JsonMap, Tool, ToolContext, ToolError, ToolOutput, tool::req_str,
};
use serde_json::{Value, json};

/// A model's declaration that its current turn is over. The final answer
/// stays in the assistant message beside the call.
///
/// A host opts in by offering this tool and enabling the agent's explicit-end
/// policy. Using `builtin_tools` alone does not enable it.
#[derive(Debug, Clone, Copy, Default)]
pub struct EndTurnTool;

#[async_trait]
impl Tool for EndTurnTool {
    fn name(&self) -> &str {
        END_TURN
    }

    fn description(&self) -> String {
        "End the current turn. Put your final answer in the assistant message and call \
         EndTurn alone. Choose complete if finished, blocked if you cannot proceed, or \
         needs_input if the user needs to answer a question. This call does not wait."
            .into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"status": {"type": "string", "enum": EndTurnStatus::WORDS}},
            "required": ["status"],
            "additionalProperties": false
        })
    }

    fn prompt_guide(&self) -> Option<String> {
        Some(
            "End every turn with EndTurn, alone, after your final answer. A reply with no tool call \
             is sent back to you: if you said you would do something, make that call now."
                .into(),
        )
    }

    fn kind(&self) -> &str {
        "agent.end_turn"
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let status = req_str(&input, "status")?
            .parse::<EndTurnStatus>()
            .map_err(|error| ToolError::Input(error.to_string()))?;
        if input.len() != 1 {
            return Err(ToolError::Input("EndTurn takes only status".into()));
        }
        Ok(ToolOutput::text(status.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use haest_core::ShutWorkspace;

    use super::*;

    #[tokio::test]
    async fn accepts_exactly_the_three_statuses_and_no_other_arguments() {
        assert!(EndTurnTool.read_only());
        let schema = EndTurnTool.parameters();
        assert_eq!(
            schema["properties"]["status"]["enum"],
            json!(EndTurnStatus::WORDS)
        );
        assert_eq!(schema["required"], json!(["status"]));
        assert_eq!(schema["additionalProperties"], false);
        let ctx = ToolContext::new("/", ShutWorkspace);
        for status in EndTurnStatus::ALL {
            let args = json!({"status": status}).as_object().unwrap().clone();
            let output = EndTurnTool.execute(args, &ctx).await.unwrap();
            assert_eq!(output.content, status.as_str());
            assert!(!output.is_error && !output.waits);
        }
        for args in [
            json!({}),
            json!({"status": "invalid"}),
            json!({"status": false}),
            json!({"status": "complete", "text": "done"}),
        ] {
            assert!(
                EndTurnTool
                    .execute(args.as_object().unwrap().clone(), &ctx)
                    .await
                    .is_err()
            );
        }
    }
}
