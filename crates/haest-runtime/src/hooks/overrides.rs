//! What a peer changes about compaction while the conversation runs: where
//! it compacts (a share of the window), and whether an idle conversation
//! compacts before its cache expires. Held for the process only: the
//! settings stay the record, and a resume starts from them again.

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use haest_core::cache::{CachePlan, CachePolicy, IdleAction, IdleState, RequestShape};
use haest_settings::{CacheSettings, CompactBeforeExpire, MinContext};

/// How big an idle conversation must be before a peer's "compact when idle"
/// compacts it: a quarter of the window. haest still compacts only when the
/// summary and the smaller next write cost less than writing it all again.
const IDLE_MIN_CONTEXT: MinContext = MinContext::Share(0.25);

/// The peer's choices; 0 = the settings' own.
#[derive(Debug, Default)]
pub(crate) struct CompactOverrides {
    /// Compact at this percent of the window (1-99).
    percent: AtomicU8,
    /// 1 = compact when idle, 2 = never, 0 = as the settings say.
    idle: AtomicU8,
}

impl CompactOverrides {
    /// Compact at `percent` of the window from the next check on; 0 = the
    /// settings' mark again.
    ///
    /// # Errors
    ///
    /// Above 99: a conversation must compact before its window is full.
    pub(crate) fn set_percent(&self, percent: u8) -> Result<(), String> {
        if percent > 99 {
            return Err(format!(
                "compact at 1 to 99 percent of the window (0 = the settings'), not {percent}"
            ));
        }
        self.percent.store(percent, Ordering::Relaxed);
        Ok(())
    }

    /// The share of the window to compact at, when a peer set one.
    pub(crate) fn threshold(&self) -> Option<f64> {
        let percent = self.percent.load(Ordering::Relaxed);
        (percent > 0).then(|| f64::from(percent) / 100.0)
    }

    /// Whether an idle conversation compacts before its cache expires.
    pub(crate) fn set_idle(&self, on: bool) {
        self.idle.store(if on { 1 } else { 2 }, Ordering::Relaxed);
    }

    fn idle(&self) -> Option<bool> {
        match self.idle.load(Ordering::Relaxed) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
}

/// The settings' cache policy, with a peer's idle-compaction choice over
/// every model's.
pub(crate) struct OverriddenCache {
    pub(crate) settings: CacheSettings,
    pub(crate) overrides: Arc<CompactOverrides>,
}

#[warn(clippy::missing_trait_methods)]
impl CachePolicy for OverriddenCache {
    fn plan(&self, request: &RequestShape<'_>) -> CachePlan {
        self.settings.plan(request)
    }

    fn on_idle(&self, idle: &IdleState<'_>) -> IdleAction {
        let Some(on) = self.overrides.idle() else {
            return self.settings.on_idle(idle);
        };
        let mut settings = self.settings.clone();
        settings.compact_before_expire = if on {
            CompactBeforeExpire::When {
                min_context: IDLE_MIN_CONTEXT,
                instructions: None,
            }
        } else {
            CompactBeforeExpire::Off
        };
        for model in settings.models.values_mut() {
            model.compact_before_expire = None;
        }
        settings.on_idle(idle)
    }
}

#[cfg(test)]
mod tests;
