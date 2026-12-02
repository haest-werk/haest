//! A peer's idle-compaction choice wins over the settings, every model's
//! override included, and leaves them alone until it is made.

use std::{sync::Arc, time::Duration};

use haest_core::{
    Message,
    cache::{CachePolicy, CacheTtl, IdleAction, IdleState},
    catalog::ModelPricing,
};
use haest_settings::{CacheSettings, CompactBeforeExpire, MinContext};

use super::{CompactOverrides, OverriddenCache};

const SPEC: &str = "anthropic:claude-sonnet-5-5";

/// A read is 1/12.5 of a 5m write, so a big prefix's summary pays.
fn priced() -> ModelPricing {
    ModelPricing::new(3.0, 0.3, 15.0).with_cache_write(3.75)
}

/// A long first message, then the short ones a compaction keeps.
fn long_history() -> Vec<Message> {
    let mut messages = vec![Message::user("x".repeat(400_000))];
    messages.extend((0..13).map(|_| Message::user("ok")));
    messages
}

/// Whether `cache` compacts a conversation idle for four minutes, holding
/// 120000 of a 200000-token window.
fn compacts(cache: &OverriddenCache) -> bool {
    let (price, history) = (priced(), long_history());
    let idle = IdleState::new(
        SPEC,
        Duration::from_secs(240),
        CacheTtl::FiveMinutes,
        120_000,
    )
    .with_context_window(200_000)
    .with_pricing(&price)
    .with_messages(&history);
    matches!(cache.on_idle(&idle), IdleAction::Compact(_))
}

fn over(settings: CacheSettings) -> (OverriddenCache, Arc<CompactOverrides>) {
    let overrides = Arc::new(CompactOverrides::default());
    let cache = OverriddenCache {
        settings,
        overrides: overrides.clone(),
    };
    (cache, overrides)
}

#[test]
fn a_peer_turns_idle_compaction_on_over_settings_that_leave_it_off() {
    let (cache, overrides) = over(CacheSettings::default());
    assert!(!compacts(&cache), "the settings leave it off");
    overrides.set_idle(true);
    assert!(compacts(&cache), "the peer turned it on");
}

#[test]
fn a_peer_turns_idle_compaction_off_over_every_model_s_setting() {
    let on = CompactBeforeExpire::When {
        min_context: MinContext::Share(0.5),
        instructions: None,
    };
    let mut settings = CacheSettings {
        compact_before_expire: on.clone(),
        ..CacheSettings::default()
    };
    let model = settings.models.entry("anthropic:*".into()).or_default();
    model.compact_before_expire = Some(on);
    let (cache, overrides) = over(settings);
    assert!(compacts(&cache), "the settings turn it on");
    overrides.set_idle(false);
    assert!(!compacts(&cache), "the peer turned it off, the model's too");
}
