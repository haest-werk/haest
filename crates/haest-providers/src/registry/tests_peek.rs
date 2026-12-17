//! `peek_model_spec_for`: what `model_spec_for` gives, told from what the
//! registry keeps, never by asking the key source.

use std::sync::{Arc, Mutex};

use haest_core::{ModelError, ModelResolver};

use crate::{ModelAliases, ProviderRegistry};

/// Every name the key source was asked, and the OpenRouter key it holds now.
#[derive(Clone, Default)]
struct Keys {
    asked: Arc<Mutex<Vec<String>>>,
    openrouter: Arc<Mutex<Option<String>>>,
}

impl Keys {
    fn asks(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// A walk passes Anthropic over (no key), then takes OpenRouter. The peek
/// cannot tell until a resolve tried them, then gives what that resolve
/// found; once OpenRouter's key is gone and a resolve found it gone, it
/// fails as the resolve did: no provider.
#[test]
fn a_peek_tells_what_the_last_resolve_found_and_asks_no_key() {
    let keys = Keys::default();
    *keys.openrouter.lock().unwrap() = Some("sk-or".into());
    let source = keys.clone();
    let registry = ProviderRegistry::new(move |name: &str| {
        source.asked.lock().unwrap().push(name.to_owned());
        let held = source.openrouter.lock().unwrap().clone();
        held.filter(|_| name == "OPENROUTER_API_KEY")
    });
    let aliases = ModelAliases::new();
    aliases
        .set_alias("fast", ["anthropic:m", "openrouter:v/m"])
        .unwrap();
    let registry = registry.with_aliases(aliases);

    assert!(
        matches!(registry.peek_model_spec_for("fast", None), Ok(None)),
        "none tried"
    );
    assert_eq!(keys.asks(), 0);

    let picked = registry.model_spec_for("fast", None).unwrap();
    assert_eq!(picked, "openrouter:v/m");
    let asks = keys.asks();
    assert_eq!(
        registry.peek_model_spec_for("fast", None).unwrap(),
        Some(picked)
    );
    assert_eq!(keys.asks(), asks, "a peek asks no key");

    *keys.openrouter.lock().unwrap() = None;
    assert!(registry.model_spec_for("fast", None).is_err());
    let asks = keys.asks();
    let gone = registry.peek_model_spec_for("fast", None);
    assert!(
        matches!(gone, Err(ModelError::NoProvider { .. })),
        "key gone: {gone:?}"
    );
    assert_eq!(keys.asks(), asks, "a peek asks no key");
}
