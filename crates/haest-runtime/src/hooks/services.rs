//! What the hooks are besides the loop's: the tools' [`ToolServices`], the
//! ledger's [`LedgerHooks`], and the per-model answers ([`TurnCapsSource`],
//! [`ModelFacts`]) from the settings and the catalog.

use std::collections::HashSet;

use haest_core::{
    __private::name_matches,
    caps::{TurnCaps, TurnCapsSource},
    catalog::{CacheFacts, InputModality, ModelFacts, ModelInfo, ModelPricing, Reasoning},
    ledger::{LedgerHooks, LedgerSnapshot},
    now_ms,
    session::SessionRecord,
    tool::ToolServices,
};
use haest_providers::Catalog;

use super::RuntimeHooks;

impl RuntimeHooks {
    /// The window of the model `spec`, in tokens: the `context_window`
    /// setting, else the built-in catalog's, else 200K.
    pub(crate) fn window(&self, spec: &str) -> u64 {
        let catalog = Catalog::builtin().model(spec);
        self.0.settings.window(catalog.map(|m| m.context_window))
    }
}

impl ToolServices for RuntimeHooks {
    fn debug(&self, message: &str) {
        if self.0.settings.debug {
            self.0.ui.debug(message);
        }
    }
}

/// The token caps follow the model's window.
impl TurnCapsSource for RuntimeHooks {
    fn turn_caps(&self, spec: &str) -> Option<TurnCaps> {
        Some(self.0.settings.turn_caps_for(self.window(spec)))
    }
}

/// The facts are the built-in catalog's rows.
/// The catalog's answers, with providers.json's prices, cache facts and
/// nudges over them ([`CatalogFacts`](haest_providers::CatalogFacts)).
#[warn(clippy::missing_trait_methods)]
impl ModelFacts for RuntimeHooks {
    fn model_info(&self, spec: &str) -> Option<ModelInfo> {
        self.0.facts.model_info(spec)
    }

    fn input_modalities(&self, spec: &str) -> Option<HashSet<InputModality>> {
        self.0.facts.input_modalities(spec)
    }

    fn reasoning(&self, spec: &str) -> Option<Reasoning> {
        self.0.facts.reasoning(spec)
    }

    fn pricing(&self, spec: &str) -> Option<ModelPricing> {
        self.0.facts.pricing(spec)
    }

    fn cache_facts(&self, spec: &str) -> Option<CacheFacts> {
        self.0.facts.cache_facts(spec)
    }

    /// The facts' answer, but for a model the `quiet_nudge_off` setting
    /// names: the user's own off switch, for any model, a built-in
    /// provider's included.
    fn nudge_text_end(&self, spec: &str) -> bool {
        let off = (self.0.settings.quiet_nudge_off.iter()).any(|p| name_matches(spec, p));
        !off && self.0.facts.nudge_text_end(spec)
    }
}

impl LedgerHooks for RuntimeHooks {
    fn persist(&self, snapshot: &LedgerSnapshot) {
        self.append(&SessionRecord::Ledger {
            t: now_ms(),
            ledger: snapshot.clone(),
        });
    }

    fn warn(&self, text: &str) {
        RuntimeHooks::warn(self, text);
    }
}
