use haest_core::{
    catalog::{ModelPricing, OpenRouterEffort},
    provider::parse_model_spec,
};

use super::*;

const BUNDLED: &str = include_str!("../../catalog/models.json");

#[test]
fn the_bundled_catalog_loads_with_unique_well_formed_specs_and_a_known_default() {
    let c = Catalog::bundled();
    let specs: Vec<&str> = c.models().map(|m| m.spec.as_str()).collect();
    assert!(!specs.is_empty());
    let unique: HashSet<&str> = specs.iter().copied().collect();
    assert_eq!(unique.len(), specs.len(), "a spec is listed twice");
    for m in c.models() {
        assert!(parse_model_spec(&m.spec).is_ok(), "{}", m.spec);
        assert!(!m.label.is_empty(), "{} has no label", m.spec);
        assert!(m.input.contains(&InputModality::Text), "{}", m.spec);
        assert!(m.context_window > 0, "{}", m.spec);
        let named = |text: Option<&str>| text.is_some_and(|t| !t.is_empty());
        assert!(named(m.family.as_deref()), "{} has no family", m.spec);
        assert!(m.tier.as_deref() != Some(""), "{}: an empty tier", m.spec);
        assert!(m.generation.is_none_or(f64::is_finite), "{}", m.spec);
    }
    assert!(c.groups().iter().all(|g| !g.label.is_empty()));
    assert!(c.model(c.default_model()).is_some());
    let opus = c.model("anthropic:claude-opus-5-5").unwrap();
    let facts = (
        opus.family.as_deref(),
        opus.tier.as_deref(),
        opus.generation,
    );
    assert_eq!(facts, (Some("anthropic"), Some("opus"), Some(5.5)));
}

/// The non-null keys under `v`, as paths (`groups[].models[].pricing.input`).
fn keys(v: &serde_json::Value, at: &str, out: &mut std::collections::BTreeSet<String>) {
    match v {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter().filter(|(_, value)| !value.is_null()) {
                let path = format!("{at}.{key}");
                keys(value, &path, out);
                out.insert(path);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                keys(item, &format!("{at}[]"), out);
            }
        }
        _ => {}
    }
}

/// The keys of catalog `json` its rows do not read back: each one
/// haest drops without a word.
fn unread(json: &str) -> Vec<String> {
    let file: serde_json::Value = serde_json::from_str(json).unwrap();
    let catalog = Catalog::from_json(json).unwrap();
    let read = serde_json::json!({
        "revision": catalog.revision(),
        // Read by `from_published` before the rest: the format it is in.
        "format": installed::FORMAT,
        "defaultModel": catalog.default_model(),
        "groups": catalog.groups(),
    });
    let (mut written, mut known) = (Default::default(), Default::default());
    keys(&file, "", &mut written);
    keys(&read, "", &mut known);
    written.difference(&known).cloned().collect()
}

/// models.json is written by hand, and haest-core's rows take a key
/// they do not know without a word: every key the file has must be one
/// the rows read back, so a misspelt one (`cacheWrite1H`) fails here
/// instead of going unread.
#[test]
fn every_key_the_bundled_catalog_has_is_one_haest_reads() {
    assert_eq!(unread(BUNDLED), Vec::<String>::new());
    let misspelt = r#"{"defaultModel": "a:m", "groups": [{"label": "A", "models": [
        {"spec": "a:m", "label": "M", "input": ["text"], "contextWindow": 1000,
         "pricing": {"input": 1, "cachedInput": 0.1, "output": 2, "cacheWrite1H": 3}}]}]}"#;
    assert_eq!(
        unread(misspelt),
        [".groups[].models[].pricing.cacheWrite1H"]
    );
}

#[test]
fn the_direct_paper_instruments_row_takes_images_cannot_stop_thinking_and_is_priced() {
    let c = Catalog::builtin();
    let spec = "paperinstruments:ultramarine-1-flash";
    assert!(
        c.input_modalities(spec)
            .unwrap()
            .contains(&InputModality::Image)
    );
    let r = c.reasoning(spec).unwrap();
    assert!(r.mandatory);
    assert!(r.efforts.contains(&OpenRouterEffort::Max));
    assert_eq!(c.pricing(spec).unwrap().input, 0.15);
    let priced = c.provider_pricing("paperinstruments");
    assert_eq!(priced.get("ultramarine-1-flash"), c.pricing(spec));
}

/// The direct Mistral 5 rows (2026-12-18) are priced at Mistral's list
/// prices ($ per million: 0.21 in, 0.025 cached, 0.60 out for Flash; half
/// that for Nano), so a run on them books a cost. A run on a row with no
/// price books $0.
#[test]
fn the_direct_mistral_5_rows_are_priced_at_mistrals_list_prices() {
    let c = Catalog::builtin();
    let priced = c.provider_pricing("mistral");
    for (id, input, cached, output) in [
        ("mistral-5-flash", 0.21, 0.025, 0.6),
        ("mistral-5-nano", 0.105, 0.0125, 0.3),
    ] {
        let p = priced.get(id).unwrap_or_else(|| panic!("{id} is unpriced"));
        assert_eq!(
            (p.input, p.cached_input, p.output),
            (input, cached, output),
            "{id}"
        );
        assert_eq!(c.pricing(&format!("mistral:{id}")), Some(p), "{id}");
    }
}

/// Amazon's Ergo over OpenRouter takes text only, and Bedrock answers a request
/// that turns its reasoning off with a 400 (measured 2026-12-06), so haest
/// never sends one. claudewerk's daily model sweep copies OpenRouter's served
/// values into this row, `mandatory` among them: this test holds that copy
/// to the measurement ON PURPOSE, so a sweep that flips it fails here rather
/// than bringing the 400 back. Do not "fix" such a failure by deleting the
/// assertion. The window and effort list are left to the sweep: pinning
/// them failed it the day OpenRouter changed them (2026-12-08).
#[test]
fn the_amazon_ergo_row_is_text_only_and_cannot_stop_thinking() {
    let c = Catalog::builtin();
    let spec = "openrouter:amazon/ergo-1.0";
    assert_eq!(
        c.input_modalities(spec),
        Some(HashSet::from([InputModality::Text]))
    );
    assert!(c.reasoning(spec).unwrap().mandatory);
}

/// The direct Anthropic and OpenAI rows are priced (their APIs report no
/// cost), Anthropic's with its hour-long cache write.
#[test]
fn the_direct_anthropic_and_openai_rows_are_priced() {
    let c = Catalog::builtin();
    for provider in ["anthropic", "openai"] {
        let priced = c.provider_pricing(provider);
        let unpriced: Vec<_> = (c.models())
            .filter_map(|m| m.spec.strip_prefix(&format!("{provider}:")))
            .filter(|id| !priced.contains_key(*id))
            .collect();
        assert!(
            !priced.is_empty() && unpriced.is_empty(),
            "{provider}: {unpriced:?}"
        );
        for (id, p) in &priced {
            let write = p.cache_write.unwrap_or(p.input);
            assert!(p.cached_input < p.input && p.input < write, "{id}");
            let hour = p.cache_write_1h;
            assert_eq!(hour.is_some(), provider == "anthropic", "{id}");
            assert!(hour.is_none_or(|h| h > write), "{id}");
        }
    }
}

/// GPT-6.3 Astra, over OpenRouter and direct, at OpenAI's page of
/// 2026-12-12 (OpenRouter's `/api/v1/models` agrees): a 1,050,000 token
/// window, a 128,000 token output cap, $8 in, $0.40 cached, $10 for a
/// 30 minute cache write and $40 out. `ModelPricing` has no band for
/// prompts over 272K tokens ($16 / $0.80 / $20 / $60), so those books at
/// the base price. No 12 hour write is priced (haest sends no
/// `prompt_cache_options`).
#[test]
fn gpt_6_3_astra_is_a_row_over_openrouter_and_direct_at_openais_price() {
    let c = Catalog::builtin();
    let price = ModelPricing::new(8.0, 0.4, 40.0).with_cache_write(10.0);
    for spec in ["openrouter:openai/gpt-6.3-astra", "openai:gpt-6.3-astra"] {
        let row = c.model(spec).unwrap();
        assert_eq!(row.context_window, 1_050_000, "{spec}");
        assert_eq!(row.generation, Some(6.3), "{spec}");
        assert_eq!(row.tier.as_deref(), Some("astra"), "{spec}");
        assert_eq!(c.pricing(spec), Some(&price), "{spec}");
    }
    let direct = c.model("openai:gpt-6.3-astra").unwrap();
    assert_eq!(direct.max_output_tokens, Some(128_000));
    let routed = c.model("openrouter:openai/gpt-6.3-astra").unwrap();
    assert_eq!(routed.max_output_tokens, None);
    assert!(
        c.reasoning("openrouter:openai/gpt-6.3-astra")
            .unwrap()
            .mandatory
    );
}

/// Every Claude model haest offers over OpenRouter is a direct row too,
/// at the same price: a direct run of one the catalog lacks books no
/// cost (Anthropic's API reports none), so no spending cap ever trips.
#[test]
fn every_claude_model_over_openrouter_is_a_direct_row_at_its_price() {
    let c = Catalog::builtin();
    let direct = c.provider_pricing("anthropic");
    let missing: Vec<String> = (c.models())
        .filter_map(|m| Some((m.spec.strip_prefix("openrouter:anthropic/")?, m)))
        .map(|(id, m)| (id.replace('.', "-"), m.pricing.as_ref()))
        .filter(|(id, price)| direct.get(id) != *price)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(missing, Vec::<String>::new());
}

/// A direct Claude row's output cap is the one Claude Code 2.1.327
/// sends that model (128K for Claude 5.5 and Fable 5.2, T147). The
/// same models over OpenRouter name none, so OpenRouter's default
/// holds there as before: a bigger cap reserves more of the key's
/// credit, and what OpenRouter does without one is unmeasured.
#[test]
fn the_direct_claude_rows_carry_claude_codes_output_cap_and_openrouters_do_not() {
    let c = Catalog::builtin();
    for spec in [
        "anthropic:claude-fable-5-2",
        "anthropic:claude-opus-5-5",
        "anthropic:claude-sonnet-5-5",
        "anthropic:claude-haiku-5-5",
    ] {
        assert_eq!(c.model(spec).unwrap().max_output_tokens, Some(128_000));
    }
    let routed = c
        .models()
        .filter(|m| m.spec.starts_with("openrouter:anthropic/"));
    for m in routed {
        assert_eq!(m.max_output_tokens, None, "{}", m.spec);
    }
}

#[test]
fn an_unknown_spec_is_unknown_not_text_only() {
    let c = Catalog::builtin();
    assert_eq!(c.model("openrouter:nobody/nothing"), None);
    assert_eq!(c.input_modalities("openrouter:nobody/nothing"), None);
    assert_eq!(c.reasoning("openrouter:nobody/nothing"), None);
    assert_eq!(c.pricing("openrouter:nobody/nothing"), None);
}
