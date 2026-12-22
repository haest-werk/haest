//! T144: an ended member's history on disk, when the host keeps sidechains
//! ([`SubagentParent::sidechains`](crate::agents::SubagentParent::sidechains)): written as its turn ends, read back when
//! a restart brings it back or memory pushed it out.

use haest_core::Message;

use super::{SubagentHub, reopen::caches};
use crate::agents::{
    AgentRef, Sidechains,
    members::{HistoryCache, Kept},
    sidechain::Meta,
};

impl SubagentHub {
    /// Where ended members are kept on disk now, while `subagent_resumes` is
    /// above 0 and the host has a place; asked each time (a fresh
    /// conversation is another place).
    pub(super) fn sidechains(&self) -> Option<Sidechains> {
        if self.0.caps.resumes == 0 {
            return None;
        }
        self.0.parent.sidechains()
    }

    /// Write `name`'s `history` (None: its meta alone) and `meta`; whether
    /// the history landed. A failure is logged, never raised: the member is
    /// kept in memory all the same.
    pub(super) async fn persist(
        &self,
        name: &str,
        meta: &Meta,
        history: Option<&[Message]>,
    ) -> bool {
        let Some(side) = self.sidechains() else {
            return false;
        };
        match side.save(name, meta, history).await {
            Ok(()) => history.is_some(),
            Err(e) => {
                let log = format!("subagent {name}: its history was not kept on disk: {e}");
                self.0.parent.deps().services().debug(&log);
                false
            }
        }
    }

    /// `name` is not kept on disk any more: its durable run is its one owner.
    pub(super) async fn unpersist(&self, name: &str) {
        if let Some(side) = self.sidechains() {
            side.forget(name).await;
        }
    }

    /// The history of the member `name` that was kept on disk, as its turn
    /// number `generation` ended.
    ///
    /// # Errors
    ///
    /// Why it cannot be read, as main reads it.
    pub(super) async fn load(&self, name: &str, generation: u32) -> Result<Vec<Message>, String> {
        let Some(side) = self.sidechains() else {
            return Err("its history is on disk and this conversation keeps none".into());
        };
        side.load(name, generation)
            .await
            .map_err(|e| format!("its history could not be read back: {e}"))
    }

    /// A resumed conversation (after a restart): the members the last one
    /// kept on disk are kept again, so a message from main resumes each, its
    /// history read then. Call it before the conversation's first turn;
    /// members already known keep what they have. How many came back.
    pub async fn restore_ended(&self) -> usize {
        let Some(side) = self.sidechains() else {
            return 0;
        };
        let listing = side.list().await;
        for problem in &listing.problems {
            let log = format!("subagents kept on disk: {problem}");
            self.0.parent.deps().services().debug(&log);
        }
        let found = listing.found;
        let max = self.0.caps.resumes;
        let deps = self.0.parent.deps();
        let mut members = self.lock_members();
        let mut back = 0;
        for (name, meta) in found {
            // What its last plan cached is not on disk: cold, unless its
            // model has no cache to lose.
            let cache = if caches(deps.facts(), &meta.model_spec) {
                HistoryCache::Unknown
            } else {
                HistoryCache::Nothing
            };
            let kept = Kept {
                me: AgentRef {
                    name,
                    depth: meta.depth,
                },
                description: meta.description,
                subagent_type: meta.subagent_type,
                omit_context: meta.omit_context,
                cwd: meta.cwd,
                model_spec: meta.model_spec,
                agent: None,
                persisted: true,
                last_turn: meta.last_turn,
                ended: None,
                cache_used: None,
                cache,
                history_tokens: 0,
                reopened: meta.reopened,
                pending: Vec::new(),
                tick: None,
            };
            back += usize::from(members.restore_kept(kept, max));
        }
        back
    }
}
