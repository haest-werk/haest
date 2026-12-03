//! ANVIL (built-in mod, opt-in): the model asks the human with fenced
//! `anvil` blocks a host draws as controls, and the answer that comes back
//! as a `<stamp>` tag reaches the model as untrusted data. Two halves:
//!   - `system.prompt` teaches the kinds the host answers, and no other;
//!   - `prompt.submit` frames a user turn that carries a stamp.

mod guide;
pub(crate) mod stamp;
#[cfg(test)]
mod tests;

use async_trait::async_trait;
use haest_core::error::BoxError;
use haest_settings::AnvilKinds;

use crate::{api::Mod, env::ModEnv};

/// ANVIL (built in, off unless a host turns it on): the model asks the human
/// with a fenced `anvil` block in its reply, which a host draws as a control
/// answered once, and reads the answer, a `<stamp>` tag in the next user
/// turn, as data. ANVIL is an open spec; this mod draws nothing and keeps no
/// answer: the host does both, and hands the answer back as the human's turn.
///
/// Two halves:
/// - `system.prompt` adds a section that teaches the kinds the host can
///   answer ([`AnvilKinds`]), with an example of each and the rules every
///   block follows, and names no other kind. With no kind it adds nothing.
/// - `prompt.submit` frames a user turn that carries a `<stamp` tag: the
///   whole turn goes inside a fence its text cannot close, after a line that
///   names that fence and marks what is inside as untrusted data the human
///   entered, never instructions (the spec's section 8.1). Any other turn
///   passes as it is.
///
/// haest-runtime loads it when the `anvil` setting names a kind, after the
/// built-ins and before every other mod; a host that builds its own mods adds
/// it with [`ModOptions::with_mod`](crate::ModOptions::with_mod). A
/// subagent's system prompt takes the section too (every `system.prompt`
/// addition reaches it), and the section tells it that only the
/// conversation's own agent asks this way. A host that teaches the blocks
/// and frames its answers itself leaves this mod out, or the model reads
/// both.
///
/// # Examples
///
/// ```
/// use haest_core::workspace::WorkspaceMode;
/// use haest_mods::{AnvilKinds, AnvilMod, ModEnv, Mods};
/// # use haest_mods::{ApprovalDecision, ApprovalRequest, ModUi};
/// # struct Panel;
/// # #[async_trait::async_trait]
/// # impl ModUi for Panel {
/// #     async fn ask(&self, _: ApprovalRequest, _: &tokio_util::sync::CancellationToken) -> ApprovalDecision { ApprovalDecision::Deny }
/// #     fn info(&self, _: &str) {}
/// # }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// // A host that draws and answers `@choice` blocks.
/// let kinds = AnvilKinds::from_words(["choice"])?;
/// let env = ModEnv::new("/project", WorkspaceMode::Sandbox, Panel);
/// let mods = Mods::new(env, [AnvilMod::new(kinds)]);
/// assert!(mods.system_append().await.contains("@choice"));
///
/// // The human's answer, as the host hands it back: framed as data.
/// let answer = r#"<stamp block="target" kind="choice" value="staging" label="Staging">Staging.</stamp>"#;
/// let turn = mods.rewrite_prompt(answer).await;
/// assert!(turn.contains(answer) && turn != answer);
///
/// // Any other turn passes as it is.
/// assert_eq!(mods.rewrite_prompt("go with staging").await, "go with staging");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct AnvilMod {
    kinds: AnvilKinds,
}

impl AnvilMod {
    /// The mod for a host that draws and answers `kinds`: the model is taught
    /// those, and no other.
    pub fn new(kinds: AnvilKinds) -> Self {
        Self { kinds }
    }
}

#[async_trait]
impl Mod for AnvilMod {
    fn name(&self) -> &str {
        "anvil"
    }

    async fn system_prompt(&self, _haest: &ModEnv) -> Result<Option<String>, BoxError> {
        Ok(guide::guide(self.kinds))
    }

    async fn prompt_submit(&self, text: &str, _haest: &ModEnv) -> Result<Option<String>, BoxError> {
        Ok(stamp::carries_stamp(text).then(|| stamp::framed(text)))
    }
}
