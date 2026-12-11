//! Compaction as the runtime does it: when ([`RuntimeHooks::compaction_for`])
//! and how ([`RuntimeHooks::compact_now`]), the spend of the summary calls
//! included.

use std::sync::atomic::Ordering;

use haest_core::{
    Agent,
    compaction::{CompactionError, CompactionOptions, CompactionResult, compact},
    error::report,
    now_ms,
    session::SessionRecord,
};
use tokio_util::sync::CancellationToken;

use super::RuntimeHooks;

/// Who asks for a compaction ([`RuntimeHooks::compact_now`]): it decides
/// whether the human is told it started, and whether a conversation with
/// nothing to cut yet is told so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compact {
    /// The human's /compact ([`Runtime::compact`](crate::Runtime::compact)):
    /// the human hears "Compacting the conversation..." as it starts, and
    /// "Nothing to compact yet." when there is nothing to cut.
    Manual,
    /// The loop's own check before a model call: nothing to cut stays silent.
    Auto,
}

impl RuntimeHooks {
    /// When to compact a conversation on the model `spec`: at 80% of its
    /// [`window`](Self::window), or at the `compact_at` setting when that is
    /// lower and not 0; at the share a peer set instead, when one did (the
    /// setting no longer caps it: the peer named the mark). About the last
    /// 12 messages are kept as they are.
    pub(crate) fn compaction_for(&self, spec: &str) -> CompactionOptions {
        let base = CompactionOptions::new(self.window(spec));
        match self.compact_overrides().threshold() {
            Some(threshold) => CompactionOptions { threshold, ..base },
            None => CompactionOptions {
                ceiling: Some(self.settings().caps.compact_at).filter(|n| *n > 0),
                ..base
            },
        }
    }

    /// Where a conversation on the model `spec` compacts itself, in tokens:
    /// the mark [`compaction_for`](Self::compaction_for)'s check reads.
    #[cfg(any(test, feature = "session"))]
    pub(crate) fn compacts_at(&self, spec: &str) -> Option<u64> {
        use haest_core::threshold::Threshold;
        let cfg = self.compaction_for(spec);
        let mark = cfg.mark().value(Some(cfg.context_window as f64))?;
        Some(mark as u64)
    }

    /// Compact `agent`'s conversation now: the older messages become one
    /// summary, the latest are kept, and the session file records it
    /// ([`saved`](Self::saved), through the agent's hooks). Each summary
    /// call's cost goes on the conversation's spend as it comes back (core's
    /// `compact` books it), summary or not.
    ///
    /// `by` says who asked: only the human's [`Compact::Manual`] hears that it
    /// started, and that there was nothing to cut. `cancel` stops the summary
    /// call.
    ///
    /// # Errors
    ///
    /// When no summary came out: the history is as it was. The error is said
    /// to the UI already, unless `cancel` fired: then the human stopped it,
    /// and the turn ends as aborted.
    pub(crate) async fn compact_now(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
        by: Compact,
    ) -> Result<(), CompactionError> {
        let cfg = self.compaction_for(agent.model_spec());
        let manual = by == Compact::Manual;
        // The summary call can take a minute. No turn runs meanwhile, so
        // nothing else would show the human that /compact took: a line for
        // every reader, and the UI's own sign that it runs (a spinner).
        let humans = manual.then(|| {
            self.info("Compacting the conversation...");
            HumansCompaction::new(self)
        });
        let done = compact(agent, cancel, &cfg).await;
        drop(humans);
        match done {
            Ok(None) if manual => self.info("Nothing to compact yet."),
            Ok(None | Some(_)) => {}
            Err(e) => {
                if !cancel.is_cancelled() {
                    self.error(&compaction_failed(&e));
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// A compaction of the conversation, whoever made it (the runtime's own,
    /// the human's /compact, a mod's): the session file records it, so a
    /// resume rebuilds the history the agent has now, and the UI is told
    /// ([`Ui::compacted`](crate::Ui::compacted)).
    pub(super) fn saved(&self, res: &CompactionResult) {
        self.append(&SessionRecord::Compaction {
            t: now_ms(),
            summary: res.summary.clone(),
            kept: res.kept,
            held_open: res.held_open,
        });
        let manual = self.0.manual_compaction.load(Ordering::Relaxed);
        self.0.ui.compacted(res, manual);
    }
}

/// The human's /compact, while it runs: the compaction it makes is theirs
/// ([`saved`](RuntimeHooks::saved)), and the UI is told it runs
/// ([`Ui::compacting`](crate::Ui::compacting)). Both end once this drops,
/// dropped where it waits too (a host that gave up on it), so no host shows
/// it for good and no compaction after it is taken for the human's.
struct HumansCompaction<'a>(&'a RuntimeHooks);

impl<'a> HumansCompaction<'a> {
    fn new(hooks: &'a RuntimeHooks) -> Self {
        hooks.0.manual_compaction.store(true, Ordering::Relaxed);
        hooks.0.ui.compacting(true);
        Self(hooks)
    }
}

impl Drop for HumansCompaction<'_> {
    fn drop(&mut self) {
        self.0.0.manual_compaction.store(false, Ordering::Relaxed);
        self.0.0.ui.compacting(false);
    }
}

/// What the human and a failed turn are told when a summary did not come out.
pub(super) fn compaction_failed(e: &CompactionError) -> String {
    format!("Compaction failed: {}", report(e))
}
