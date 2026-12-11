//! A providers.json entry's JSON, read and checked:
//! [`CustomProviderConfig::from_json`].

use std::collections::HashMap;

use haest_core::catalog::{OpenRouterEffort, Reasoning};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{CustomProviderConfig, Dialect};
use crate::registry::{EntryProblem, UnknownKey};

/// The keys a providers.json entry has, in the order its docs list them.
pub(in crate::registry) const ENTRY_KEYS: [&str; 10] = [
    "type",
    "baseURL",
    "apiKey",
    "apiKeyEnv",
    "headers",
    "sessionHeader",
    "reasoningEffort",
    "pricing",
    "cache",
    "nudgeTextEnd",
];

/// The entry key `key` is a misspelling of, if one is close: the same
/// letters in another case or with `_` or `-` between them
/// (`baseUrl`, `base_url`), or at most two letters off (`header`).
fn meant(key: &str) -> Option<&'static str> {
    let plain = |k: &str| -> Vec<u8> {
        k.bytes()
            .filter(u8::is_ascii_alphanumeric)
            .map(|b| b.to_ascii_lowercase())
            .collect()
    };
    let written = plain(key);
    ENTRY_KEYS
        .iter()
        .map(|known| (edit_distance(&written, &plain(known)), *known))
        .filter(|(distance, _)| *distance <= 2)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, known)| known)
}

/// How many letters must be added, removed or changed to make `a` into `b`.
fn edit_distance(a: &[u8], b: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let changed = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// The string `key` holds, None when the entry has no `key`; any other value
/// (`null` included) is refused, so a `baseURL` that is not a string never
/// reads as "the dialect's own API".
fn opt_string(v: &Value, key: &'static str) -> Result<Option<String>, EntryProblem> {
    let found = match v.get(key) {
        None => return Ok(None),
        Some(Value::String(s)) => return Ok(Some(s.clone())),
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Number(_)) => "a number",
        Some(Value::Array(_)) => "a list",
        Some(Value::Object(_)) => "an object",
    };
    Err(EntryProblem::NotAString { key, found })
}

/// `type`: no value is Chat Completions; anything but a known word is refused.
fn dialect(v: Option<&Value>) -> Result<Dialect, EntryProblem> {
    let word = match v {
        None | Some(Value::Null) => return Ok(Dialect::OpenAi),
        Some(Value::String(word)) => word.clone(),
        Some(other) => other.to_string(),
    };
    word.parse().map_err(EntryProblem::UnknownType)
}

fn reasoning(v: Option<&Value>) -> Result<Option<Reasoning>, EntryProblem> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let (Some(efforts), Some(mandatory)) = (
        v.get("efforts").and_then(Value::as_array),
        v.get("mandatory").and_then(Value::as_bool),
    ) else {
        return Err(EntryProblem::ReasoningEffort);
    };
    // A level haest has no name for can never be chosen; it is skipped, not refused.
    let efforts = efforts
        .iter()
        .filter_map(|e| e.as_str()?.parse::<OpenRouterEffort>().ok());
    Ok(Some(Reasoning::new(efforts).with_mandatory(mandatory)))
}

/// A `{ "<model id>": row }` object (`pricing`, `cache`, `nudgeTextEnd`), each row read as
/// `T`; one that does not read is `problem(model, why)`.
fn by_model<T: DeserializeOwned>(
    v: Option<&Value>,
    problem: fn(String, serde_json::Error) -> EntryProblem,
) -> Result<HashMap<String, T>, EntryProblem> {
    v.and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(model, row)| {
            let row = serde_json::from_value(row.clone())
                .map_err(|source| problem(model.clone(), source))?;
            Ok((model.clone(), row))
        })
        .collect()
}

impl CustomProviderConfig {
    /// Read the providers.json entry `name`; a key the entry does not have, a
    /// mistyped dialect, a malformed effort list or price is refused, never
    /// sent or booked as garbage.
    ///
    /// No `type` is Chat Completions. An effort level haest has no name for is
    /// skipped.
    ///
    /// # Errors
    ///
    /// The [`EntryProblem`] when the entry is not a JSON object, has a key
    /// [`CustomProviderConfig`]'s table does not list (`baseUrl` for
    /// `baseURL`), its `type` is neither `"openai"` nor `"anthropic"`, its
    /// `baseURL`, `apiKey` or `apiKeyEnv` is not a string (`null` included:
    /// delete `apiKey` or `apiKeyEnv` to leave it unset; a `baseURL` takes the
    /// server's URL, since an entry with none is one for the dialect's own
    /// API), `sessionHeader` is not a string,
    /// `reasoningEffort` lacks an `efforts` array or a `mandatory` boolean,
    /// a `pricing` row lacks a numeric `input`, `cachedInput` or `output`, or
    /// has a `cacheWrite` or `cacheWrite1h` that is not a number, or a
    /// `cache` row has a key [`CacheFacts`](haest_core::catalog::CacheFacts)
    /// does not list or a value of the wrong kind, or a `nudgeTextEnd` row
    /// is not a boolean.
    ///
    /// ```
    /// use haest_providers::{CustomProviderConfig, Dialect, EntryProblem};
    /// use serde_json::json;
    ///
    /// # fn main() -> Result<(), EntryProblem> {
    /// let entry = json!({"type": "anthropic", "baseURL": "https://llm-gateway.example.com",
    ///                    "apiKeyEnv": "GATEWAY_API_KEY", "headers": {"X-Team": "platform"}});
    /// let cfg = CustomProviderConfig::from_json(&entry)?;
    /// assert_eq!(cfg.dialect, Dialect::Anthropic);
    /// assert_eq!(cfg.headers, [("X-Team".to_string(), "platform".to_string())]);
    ///
    /// let bad = json!({"pricing": {"m": {"input": 1}}});
    /// assert!(CustomProviderConfig::from_json(&bad).is_err());
    /// # Ok(())
    /// # }
    /// ```
    pub fn from_json(v: &Value) -> Result<Self, EntryProblem> {
        let Some(entry) = v.as_object() else {
            return Err(EntryProblem::NotAnObject);
        };
        // Read past, a misspelt `baseURL` would make this an entry for the
        // dialect's own API, which would get the entry's key.
        let unknown: Vec<UnknownKey> = entry
            .keys()
            .filter(|k| !ENTRY_KEYS.contains(&k.as_str()))
            .map(|k| UnknownKey::new(k.as_str(), meant(k)))
            .collect();
        if !unknown.is_empty() {
            return Err(EntryProblem::UnknownKeys { keys: unknown });
        }
        let headers = v
            .get("headers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect();
        Ok(Self {
            dialect: dialect(v.get("type"))?,
            base_url: opt_string(v, "baseURL")?,
            api_key: opt_string(v, "apiKey")?,
            api_key_env: opt_string(v, "apiKeyEnv")?,
            headers,
            session_header: opt_string(v, "sessionHeader")?,
            reasoning_effort: reasoning(v.get("reasoningEffort"))?,
            pricing: by_model(v.get("pricing"), |model, source| EntryProblem::Pricing {
                model,
                source,
            })?,
            cache: by_model(v.get("cache"), |model, source| EntryProblem::Cache {
                model,
                source,
            })?,
            nudge_text_end: by_model(v.get("nudgeTextEnd"), |model, source| {
                EntryProblem::NudgeTextEnd { model, source }
            })?,
        })
    }
}
