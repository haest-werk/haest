//! Reading a host's value through its [`KeySource`] so that a failure is
//! never mistaken for "unset": what the other haest crates read keys,
//! base URLs and tokens with ([`__private`](crate::__private)).

use crate::KeySource;

/// OpenRouter's API: haest's OpenRouter provider and GenerateImage both
/// call it.
pub const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1";

/// The host's value `name`: None when it has none, and its reason when
/// the value's source is set but failed
/// ([`why_none`](KeySource::why_none)), so a default never stands in for
/// a value the host meant.
///
/// # Errors
///
/// The host's reason.
pub fn read_key(keys: &dyn KeySource, name: &str) -> Result<Option<String>, String> {
    match keys.key(name) {
        Some(value) => Ok(Some(value)),
        None => keys.why_none(name).map_or(Ok(None), Err),
    }
}

/// Where this host's OpenRouter is: its `OPENROUTER_BASE_URL` key, else
/// [`OPENROUTER_URL`].
///
/// # Errors
///
/// The host's reason, when the variable's source is set but failed.
pub fn openrouter_base_url(keys: &dyn KeySource) -> Result<String, String> {
    Ok(read_key(keys, "OPENROUTER_BASE_URL")?.unwrap_or_else(|| OPENROUTER_URL.into()))
}
