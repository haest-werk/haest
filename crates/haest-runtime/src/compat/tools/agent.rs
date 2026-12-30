//! Claude's Agent default: agents run in the background unless the caller
//! says otherwise. Haest's default is foreground, so compat supplies the
//! missing field.

use async_trait::async_trait;
use haest_core::{JsonMap, ToolContext, ToolError, ToolOutput, ToolRef, tool::ToolWrapper};

pub(super) struct BackgroundAgent(pub(super) ToolRef);

#[async_trait]
impl ToolWrapper for BackgroundAgent {
    fn inner(&self) -> &ToolRef {
        &self.0
    }

    async fn execute(
        &self,
        mut input: JsonMap,
        ctx: &ToolContext,
    ) -> Result<ToolOutput, ToolError> {
        if !input.contains_key("run_in_background") {
            input.insert("run_in_background".into(), true.into());
        }
        self.0.execute(input, ctx).await
    }
}
