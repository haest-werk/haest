//! What tests of ANVIL turns share.

use anvil_md::{Answer, Fence, StampOptions, parse};
use haest::{
    core::workspace::WorkspaceMode,
    mods::{AnvilMod, ApprovalDecision, ApprovalRequest, ModEnv, ModUi, Mods},
    settings::AnvilKinds,
};
use tokio_util::sync::CancellationToken;

/// A host that asks nothing: all [`sent`] needs of one.
struct NoUi;

#[async_trait::async_trait]
impl ModUi for NoUi {
    async fn ask(&self, _: ApprovalRequest, _: &CancellationToken) -> ApprovalDecision {
        ApprovalDecision::Deny
    }

    fn info(&self, _: &str) {}
}

/// `text` as the human's turn reaches the model: through `AnvilMod`, which
/// frames a turn that carries a stamp.
pub(crate) fn sent(text: &str) -> String {
    let env = ModEnv::new("/", WorkspaceMode::Sandbox, NoUi);
    let mods = Mods::new(env, [AnvilMod::new(AnvilKinds::ALL)]);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(mods.rewrite_prompt(text))
}

/// The stamp the crate writes for picking `value` in the first block of
/// `fence`, an ANVIL fence's text.
pub(crate) fn picked(fence: &str, value: &str) -> String {
    let doc = parse(fence, Fence::Complete);
    let answer = Answer::Pick(vec![value.to_owned()]);
    let stamp = doc.blocks[0].stamp(&answer, &StampOptions::new());
    stamp.unwrap().to_xml()
}
