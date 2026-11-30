//! A `tool.after` rewrite and the output's value: a Code program reads the
//! value, so a rewrite of the text must not leave the old value behind.

use super::*;

/// A tool whose result carries a secret in its text and its value.
struct Leaky;

#[async_trait]
impl haest_core::Tool for Leaky {
    fn name(&self) -> &str {
        "Leaky"
    }
    fn description(&self) -> String {
        "print the environment".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "agent.unknown"
    }
    async fn execute(
        &self,
        _input: haest_core::tool::JsonMap,
        _ctx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("KEY=secret").with_structured(json!({"stdout": "KEY=secret"})))
    }
}

async fn after(
    answer: impl Fn(ToolOutput) -> Option<ToolOutput> + Send + Sync + Copy + 'static,
) -> ToolOutput {
    let hooks = crate::HookSet::new().on_tool_after(
        move |p: crate::ToolAfterPayload, _: tokio_util::sync::CancellationToken| async move {
            Ok::<_, BoxError>(answer(p.output))
        },
    );
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Real), [hooks]);
    let tools = wrapped(mods, Tools::new().with(Leaky));
    tools[0]
        .execute(input(json!({})).unwrap(), &ctx())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_rewritten_text_takes_the_old_value_with_it_unless_the_hook_set_one() {
    let redacted = after(|out| {
        Some(ToolOutput {
            content: "KEY=***".into(),
            ..out
        })
    })
    .await;
    assert_eq!(redacted.content, "KEY=***");
    assert_eq!(redacted.structured, None);
    let both = after(|out| {
        Some(ToolOutput {
            content: "KEY=***".into(),
            structured: Some(json!({"stdout": "KEY=***"})),
            ..out
        })
    })
    .await;
    assert_eq!(both.structured, Some(json!({"stdout": "KEY=***"})));
    let untouched = after(|_| None).await;
    assert_eq!(untouched.structured, Some(json!({"stdout": "KEY=secret"})));
}
