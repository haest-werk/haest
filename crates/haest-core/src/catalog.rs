//! The shapes of a model catalog row: who makes a model and which one it is,
//! what it takes as input, how it reasons, what it costs, what its prompt
//! cache can do and how big its context is. The rows themselves live
//! with the providers (`haest-providers`' `Catalog`, bundled from a JSON file);
//! a host may bring its own rows in the same shape.
//!
//! The loop never reads a catalog directly. It asks the host's [`ModelFacts`]
//! ([`SharedDeps::facts`](crate::SharedDeps::facts)), and the answers come from
//! these rows: the loop drops input a model cannot take ([`crate::media`]),
//! fits the reasoning level and caps the turn, and a provider adapter books a
//! cost from [`ModelPricing`].
//!
//! # Examples
//!
//! A row as the catalog file writes it (camelCase keys):
//!
//! ```
//! use haest_core::{InputModality, catalog::ModelInfo};
//!
//! let row: ModelInfo = serde_json::from_str(r#"{
//!     "spec": "openrouter:example/model-1",
//!     "label": "Example Model 1",
//!     "input": ["text", "image"],
//!     "contextWindow": 200000,
//!     "reasoning": { "mandatory": false, "efforts": ["low", "high"] },
//!     "pricing": { "input": 3.0, "cachedInput": 0.3, "output": 15.0 }
//! }"#)?;
//!
//! assert!(row.input.contains(&InputModality::Image));
//! assert_eq!(row.pricing.map(|p| p.cache_write), Some(None));
//! # Ok::<(), serde_json::Error>(())
//! ```

mod cache_facts;
mod pricing;
mod reasoning;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub use cache_facts::CacheFacts;
pub use pricing::ModelPricing;
pub use reasoning::{OpenRouterEffort, Reasoning};

/// PLUG POINT: what the host knows about a model spec
/// ([`Agent::model_spec`](crate::Agent::model_spec)), set on
/// [`SharedDeps::facts`](crate::SharedDeps::facts). Asked again before every
/// model call, so the answers may follow the model. Every method defaults to
/// "unknown"; [`NoFacts`] knows nothing.
///
/// Facts only: what the host hears about (a message, withheld media, a
/// fitted effort) goes to [`AgentHooks`](crate::AgentHooks), and its caps
/// per model are a [`TurnCapsSource`](crate::caps::TurnCapsSource).
pub trait ModelFacts: Send + Sync {
    /// The spec's whole catalog row; None = unknown. The other methods
    /// answer from it unless the host answers them itself, so a host with a
    /// catalog implements this one.
    fn model_info(&self, _spec: &str) -> Option<ModelInfo> {
        None
    }

    /// What the spec takes as input; None = unknown, media sent untouched.
    /// Media a model does not take is replaced by a note before the call.
    fn input_modalities(&self, spec: &str) -> Option<HashSet<InputModality>> {
        self.model_info(spec).map(|m| m.input.into_iter().collect())
    }

    /// The spec's reasoning row (which efforts it takes); None = unknown,
    /// effort sent as asked unless the provider says the model's reasoning
    /// is mandatory ([`Provider::reasoning_mandatory`](crate::Provider::reasoning_mandatory)).
    fn reasoning(&self, spec: &str) -> Option<Reasoning> {
        self.model_info(spec)?.reasoning
    }

    /// The spec's price; None = unpriced, and nothing that weighs a cost
    /// (keeping the cache warm, compacting before it expires) runs.
    fn pricing(&self, spec: &str) -> Option<ModelPricing> {
        self.model_info(spec)?.pricing
    }

    /// What the spec's prompt cache can do; None = unknown, a request's
    /// cache breakpoints sent as planned.
    fn cache_facts(&self, spec: &str) -> Option<CacheFacts> {
        self.model_info(spec)?.cache
    }

    /// Whether a reply of the spec's that ends a turn on text alone gets
    /// one quiet nudge to act ([`ModelInfo::nudge_text_end`]): its row's
    /// say, on unless the row turns it off. A spec with no row gets none,
    /// as no other answer here changes what the loop does for a model it
    /// knows nothing of; haest's own facts nudge such a model too
    /// (`haest_providers::CatalogFacts`: every model, T142).
    fn nudge_text_end(&self, spec: &str) -> bool {
        self.model_info(spec).is_some_and(|m| m.nudge_text_end)
    }
}

crate::plug_ref! {
    /// A [`ModelFacts`], shared: what [`SharedDeps::facts`](crate::SharedDeps::facts) holds.
    pub struct ModelFactsRef(dyn ModelFacts);
}

/// Facts about no model: every answer "unknown". [`AgentDeps::new`](crate::AgentDeps::new)'s default.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoFacts;

impl ModelFacts for NoFacts {}

crate::word_enum! {
    /// A kind of input a model accepts, in OpenRouter's names (`file` is a PDF).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum InputModality ("input modality") {
        /// Text.
        Text = "text",
        /// An image.
        Image = "image",
        /// A document: a PDF.
        File = "file",
        /// Audio.
        Audio = "audio",
        /// Video.
        Video = "video",
    }
}

/// One model as a catalog lists it: its spec, who makes it and which one it
/// is, what it takes, and what is known about its reasoning, price and
/// prompt cache.
///
/// Built with [`new`](Self::new) and the `with_*` setters, so a part it gains
/// later breaks no host; its fields read as they are.
///
/// `family`, `tier` and `generation` are written in the catalog, never read
/// out of the spec: model ids follow no shared pattern (`claude-opus-5-5`,
/// `gpt-6.1-sol-pro`, `qwen3.8-max-0902`).
///
/// ```
/// use haest_core::{
///     InputModality,
///     catalog::{ModelInfo, ModelPricing},
/// };
///
/// let row = ModelInfo::new("openrouter:example/model-1-flash", 200_000)
///     .with_label("Example Model 1 Flash")
///     .with_family("example")
///     .with_tier("flash")
///     .with_generation(1.0)
///     .with_input([InputModality::Text, InputModality::Image])
///     .with_pricing(ModelPricing::new(3.0, 0.3, 15.0));
/// assert_eq!(row.label, "Example Model 1 Flash");
/// assert_eq!(row.reasoning, None, "unknown: the effort is sent as asked");
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ModelInfo {
    /// `provider:model`, exactly what a model spec takes.
    pub spec: String,
    /// The name a picker shows.
    pub label: String,
    /// Who makes the model, as OpenRouter names its author (`anthropic`,
    /// `openai`, `google`, `x-ai`); absent = unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Which model of its family and generation it is: the words its label
    /// adds, lowercase and joined by `-` (`opus`, `flash`, `sol-pro`);
    /// absent = the label adds none, or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// The version its label carries, as a number (`5.5` for Claude Opus 5.5,
    /// `4` for Gemini 4 Argon); absent = unknown. It compares within one
    /// family only, and a float has no `5.10` after `5.9`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<f64>,
    /// What the model accepts as input.
    pub input: Vec<InputModality>,
    /// Tokens the model actually serves (the best endpoint's cap, not the advertised one).
    pub context_window: u64,
    /// The output cap one response of it gets when the host sets none
    /// ([`SharedDeps::max_output_tokens`](crate::SharedDeps::max_output_tokens)):
    /// what its vendor's own harness sends. Absent = the provider's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Absent = unknown: haest sends the effort as asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
    /// Absent = unpriced: haest books the provider's own cost, or none. Never guessed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<ModelPricing>,
    /// What its prompt cache can do; absent = unknown: haest sends a
    /// request's cache breakpoints as planned and keeps nothing warm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheFacts>,
    /// Whether a reply that would end a turn on text alone (no tool call)
    /// gets one nudge first, at a real end, once a turn: take a step you
    /// only described, or answer with nothing. The reply to it is kept in
    /// history but not shown unless it calls a tool. Every model ends turns
    /// on a progress note ("Now I'll run the tests.") at times without
    /// acting (Meta's Muse models measured in T135, Claude's seen too,
    /// T142), so it is on unless a row turns it off. Absent = true.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub nudge_text_end: bool,
}

/// [`ModelInfo::nudge_text_end`] where a row does not say it.
const fn on() -> bool {
    true
}

/// A row's [`ModelInfo::nudge_text_end`] is the default: nothing to write.
const fn is_on(nudges: &bool) -> bool {
    *nudges
}

impl ModelInfo {
    /// The model `spec` serving `context_window` tokens: labelled with its
    /// spec, taking text only, its family, tier, generation, output cap,
    /// reasoning and cache unknown, unpriced, and nudged at a text-only end.
    pub fn new(spec: impl Into<String>, context_window: u64) -> Self {
        let spec = spec.into();
        Self {
            label: spec.clone(),
            spec,
            family: None,
            tier: None,
            generation: None,
            input: vec![InputModality::Text],
            context_window,
            max_output_tokens: None,
            reasoning: None,
            pricing: None,
            cache: None,
            nudge_text_end: true,
        }
    }

    /// The name a picker shows.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Who makes the model ([`family`](Self::family)).
    #[must_use]
    pub fn with_family(mut self, family: impl Into<String>) -> Self {
        self.family = Some(family.into());
        self
    }

    /// Which model of its family it is ([`tier`](Self::tier)).
    #[must_use]
    pub fn with_tier(mut self, tier: impl Into<String>) -> Self {
        self.tier = Some(tier.into());
        self
    }

    /// The version its label carries ([`generation`](Self::generation)).
    #[must_use]
    pub fn with_generation(mut self, generation: f64) -> Self {
        self.generation = Some(generation);
        self
    }

    /// What the model accepts as input, in place of text only.
    #[must_use]
    pub fn with_input(mut self, input: impl IntoIterator<Item = InputModality>) -> Self {
        self.input = input.into_iter().collect();
        self
    }

    /// The output cap one response gets by default
    /// ([`max_output_tokens`](Self::max_output_tokens)); `0` clears it, as
    /// [`SharedDeps::with_max_output_tokens`](crate::SharedDeps::with_max_output_tokens)'s
    /// does.
    #[must_use]
    pub fn with_max_output_tokens(mut self, max_tokens: u32) -> Self {
        self.max_output_tokens = (max_tokens > 0).then_some(max_tokens);
        self
    }

    /// How the model reasons.
    #[must_use]
    pub fn with_reasoning(mut self, reasoning: Reasoning) -> Self {
        self.reasoning = Some(reasoning);
        self
    }

    /// What the model costs.
    #[must_use]
    pub fn with_pricing(mut self, pricing: ModelPricing) -> Self {
        self.pricing = Some(pricing);
        self
    }

    /// What its prompt cache can do.
    #[must_use]
    pub fn with_cache(mut self, cache: CacheFacts) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Whether a text-only reply that would end a turn gets one quiet nudge
    /// ([`nudge_text_end`](Self::nudge_text_end)).
    #[must_use]
    pub fn with_nudge_text_end(mut self, nudges: bool) -> Self {
        self.nudge_text_end = nudges;
        self
    }
}

/// A labelled group of models, as a picker shows them (by vendor, say).
///
/// Built with [`new`](Self::new), so a part it gains later breaks no host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelGroup {
    /// The group's heading.
    pub label: String,
    /// The group's models, in the order a picker lists them.
    pub models: Vec<ModelInfo>,
}

impl ModelGroup {
    /// The group `label` of `models`, in the order a picker lists them.
    pub fn new(label: impl Into<String>, models: impl IntoIterator<Item = ModelInfo>) -> Self {
        Self {
            label: label.into(),
            models: models.into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that knows its rows and nothing else: `local:m` in full,
    /// `local:plain` as [`ModelInfo::new`] makes it.
    struct Rows;
    impl ModelFacts for Rows {
        fn model_info(&self, spec: &str) -> Option<ModelInfo> {
            if spec == "local:plain" {
                return Some(ModelInfo::new(spec, 8_000));
            }
            (spec == "local:m").then(|| {
                ModelInfo::new(spec, 8_000)
                    .with_input([InputModality::Text, InputModality::Image])
                    .with_reasoning(Reasoning::new([OpenRouterEffort::High]).with_mandatory(true))
                    .with_pricing(ModelPricing::new(1.0, 0.1, 2.0))
                    .with_cache(CacheFacts::new().with_min_cacheable_tokens(1_024))
                    .with_nudge_text_end(false)
            })
        }
    }

    #[test]
    fn a_host_with_rows_answers_every_fact_from_them() {
        let inputs = Rows.input_modalities("local:m").unwrap();
        assert!(inputs.contains(&InputModality::Image));
        assert!(Rows.reasoning("local:m").unwrap().mandatory);
        assert_eq!(Rows.pricing("local:m").map(|p| p.input), Some(1.0));
        let cache = Rows.cache_facts("local:m").unwrap();
        assert_eq!(cache.min_cacheable_tokens, Some(1_024));
        assert_eq!(Rows.input_modalities("local:other"), None);
        assert_eq!(Rows.reasoning("local:other"), None);
        assert_eq!(Rows.pricing("local:other"), None);
        assert_eq!(Rows.cache_facts("local:other"), None);
        assert!(!Rows.nudge_text_end("local:m"), "its row turns it off");
        assert!(
            Rows.nudge_text_end("local:plain"),
            "a row is on unless it says"
        );
        assert!(!Rows.nudge_text_end("local:other"), "no row: no nudge");
        assert!(!NoFacts.nudge_text_end("local:m"), "no facts: no nudge");
    }

    /// The quiet nudge is on for every model (T142): a row without
    /// `nudgeTextEnd` is nudged, `false` turns it off, and only `false` is
    /// written.
    #[test]
    fn a_row_says_nudge_text_end_only_when_it_turns_it_off() {
        let row = r#"{"spec": "a:m", "label": "M", "input": ["text"], "contextWindow": 1000"#;
        let on: ModelInfo = serde_json::from_str(&format!("{row}}}")).unwrap();
        assert_eq!(on, ModelInfo::new("a:m", 1000).with_label("M"));
        assert!(on.nudge_text_end, "absent: on");
        let written = serde_json::to_value(&on).unwrap();
        assert!(written.get("nudgeTextEnd").is_none(), "{written}");
        let off: ModelInfo =
            serde_json::from_str(&format!(r#"{row}, "nudgeTextEnd": false}}"#)).unwrap();
        assert_eq!(off, on.clone().with_nudge_text_end(false));
        let written = serde_json::to_value(&off).unwrap();
        assert_eq!(written.get("nudgeTextEnd"), Some(&serde_json::json!(false)));
    }
}
