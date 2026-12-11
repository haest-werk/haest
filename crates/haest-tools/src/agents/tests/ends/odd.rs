//! The matrix's odd tools: one that panics, one that never returns, and a
//! shell behind an approval nobody answers.

use async_trait::async_trait;
use haest_core::{
    ToolRef, Tools,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
    workspace::WorkspaceMode,
};
use haest_mods::{
    ApprovalAnswer, ApprovalGate, ApprovalMod, ApprovalRequest, ModEnv, ModTools, Mods, Prompter,
};
use serde_json::{Value, json};

/// What a test tool does.
#[derive(Clone, Copy)]
pub(super) enum Does {
    Panic,
    /// Never returns, and ignores its cancel: the worst a tool can do.
    Hang,
    Run,
}

/// A tool named `name` that does `does`.
struct Odd(&'static str, Does);

pub(super) fn odd(name: &'static str, does: Does) -> Tools {
    Tools::from_iter([ToolRef::new(Odd(name, does))])
}

#[async_trait]
impl Tool for Odd {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> String {
        "a test tool".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        match self.1 {
            Does::Panic => panic!("a tool bug"),
            Does::Hang => std::future::pending().await,
            Does::Run => Ok(ToolOutput::text("ran")),
        }
    }
}

/// Nobody at the prompt: an ask is never answered.
struct Nobody;

#[async_trait]
impl Prompter for Nobody {
    async fn prompt(&self, _: &ApprovalRequest) -> ApprovalAnswer {
        std::future::pending().await
    }
}

/// A shell tool behind the real approval mod and gate (its default timeout).
pub(super) fn gated_shell() -> Tools {
    let gate = ApprovalGate::new(Nobody);
    let env = ModEnv::new("/p", WorkspaceMode::Real, gate.mod_ui(|_| {}));
    let mods = Mods::new(env, [ApprovalMod::new().with_shell_tools(["Shell"])]);
    ModTools::wrap(&mods, odd("Shell", Does::Run))
}
