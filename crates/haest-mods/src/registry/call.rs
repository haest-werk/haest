//! The tool events across every mod, for [`ModTools`](crate::ModTools):
//! `tool.before` (gates last; the first deny wins, input rewrites chain) and
//! `tool.after` (output rewrites chain).

use std::ops::ControlFlow;

use haest_core::{
    error::report,
    tool::{ToolContext, ToolError, ToolOutput},
};

use super::{Mods, nested::Reported};
use crate::{api::ModToolCall, env::ModEnv, events::ModEvent};

/// What the model reads for a call the human interrupted while a mod was deciding.
pub(super) const INTERRUPTED: &str = "Interrupted by the user before this tool ran.";

/// What `tool.before` across every mod decided about one call.
pub(super) enum Judged {
    /// Run it, with the input the mods left.
    Run(ModToolCall),
    /// A mod refused it, for this reason.
    Refused(String),
    /// The human interrupted the call while a mod was deciding.
    Interrupted,
    /// A mod failed, which is reported: the call does not run.
    Failed(Reported),
}

impl Mods {
    /// `tool.before` across every mod: the call to run, or why it must not run.
    /// A mod that fails refuses the call -- a guard that broke must not wave
    /// anything through.
    ///
    /// [`ModTools`](crate::ModTools) asks this of every call the model makes.
    /// A host asks it itself for work that is no call of its own: a command
    /// an automation will run is judged as the `Bash` call it amounts to.
    ///
    /// # Errors
    ///
    /// The call was refused or interrupted, or a mod failed.
    pub async fn before(
        &self,
        call: ModToolCall,
        ctx: &ToolContext,
    ) -> Result<ModToolCall, ToolError> {
        match self.judge(call, ctx, self.env()).await {
            Judged::Run(call) => Ok(call),
            Judged::Refused(reason) => Err(ToolError::Input(format!("Refused: {reason}"))),
            Judged::Interrupted => Err(ToolError::Input(INTERRUPTED.into())),
            Judged::Failed(failed) => Err(ToolError::Failed(format!(
                "the mod {} failed before this call, so it did not run: {}",
                failed.name,
                report(&*failed.error)
            ))),
        }
    }

    /// What every mod's `tool.before` decided about `call`, gates last, in
    /// the event `came_with` brought ([`ModEnv::for_event`]); a failure is
    /// reported here, once.
    pub(super) async fn judge(
        &self,
        mut call: ModToolCall,
        ctx: &ToolContext,
        came_with: &ModEnv,
    ) -> Judged {
        let haest = self.env().for_event(came_with);
        let (gates, rest): (Vec<_>, Vec<_>) = self.list().iter().partition(|m| m.is_gate());
        for m in rest.into_iter().chain(gates) {
            match m.tool_before(&call, ctx, &haest).await {
                Ok(decision) => {
                    if let ControlFlow::Break(reason) = decision.apply_to(&mut call) {
                        return Judged::Refused(reason);
                    }
                }
                Err(_) if ctx.cancel().is_cancelled() => return Judged::Interrupted,
                Err(e) => {
                    self.report(m.as_ref(), ModEvent::ToolBefore.as_str(), &e);
                    return Judged::Failed(match e.downcast::<Reported>() {
                        Ok(nested) => *nested,
                        Err(error) => Reported {
                            name: m.name().to_string(),
                            error,
                        },
                    });
                }
            }
        }
        Judged::Run(call)
    }

    /// `tool.after` across every mod. The tool DID run: a mod that fails leaves
    /// the output as it was, so the model never retries a call that happened.
    /// A rewrite changes what the model reads, never what the call spent: the
    /// tool's `cost_usd` and `child_cost_usd` stay, whatever the mod's output says.
    /// A rewrite of `content` that leaves `structured` as it was drops it: a
    /// Code program, which reads `structured`, must not get what the mod took
    /// out of the text (a redacted secret). Text added after the output is
    /// no rewrite: it took nothing out, and the value stands, also when the
    /// answer names none (a hook file's `{content, isError}`). So a mod takes
    /// a value away by rewriting the text, never by leaving it out.
    pub(crate) async fn after(
        &self,
        call: &ModToolCall,
        output: ToolOutput,
        ctx: &ToolContext,
    ) -> ToolOutput {
        self.after_for(call, output, ctx, self.env()).await
    }

    /// [`after`](Self::after), in the event `came_with` brought
    /// ([`ModEnv::for_event`]).
    pub(super) async fn after_for(
        &self,
        call: &ModToolCall,
        mut output: ToolOutput,
        ctx: &ToolContext,
        came_with: &ModEnv,
    ) -> ToolOutput {
        let haest = self.env().for_event(came_with);
        for m in self.list() {
            match m.tool_after(call, &output, ctx, &haest).await {
                Ok(Some(mut replaced)) => {
                    let rewrote = !replaced.content.starts_with(&output.content);
                    if rewrote && replaced.structured == output.structured {
                        replaced.structured = None;
                    } else if !rewrote && replaced.structured.is_none() {
                        // An answer of `{content, isError}` names no value.
                        replaced.structured = output.structured.take();
                    }
                    output = ToolOutput {
                        cost_usd: output.cost_usd,
                        child_cost_usd: output.child_cost_usd,
                        ..replaced
                    };
                }
                Ok(None) => {}
                Err(_) if ctx.cancel().is_cancelled() => {}
                Err(e) => self.report(m.as_ref(), ModEvent::ToolAfter.as_str(), &e),
            }
        }
        output
    }
}
