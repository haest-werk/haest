//! GenerateImage's options, from the settings and the host's keys.

use haest_core::{
    __private::{openrouter_base_url, read_key},
    KeySource,
};
use haest_settings::Settings;
use haest_tools::GenerateImageOptions;

/// `image` is on, but GenerateImage cannot call OpenRouter.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoImage {
    /// The host answers no `OPENROUTER_API_KEY`.
    #[error("image is on, but the host has no OPENROUTER_API_KEY: no GenerateImage")]
    NoKey,
    /// The host could not read the key or `OPENROUTER_BASE_URL` it set: its
    /// reason. OpenRouter's own URL never stands in for a gateway it meant.
    #[error("image is on, but no GenerateImage: {0}")]
    Unreadable(String),
}

/// GenerateImage's options: `image` on, over OpenRouter with the key the host
/// answers for `OPENROUTER_API_KEY`. On without one: why there is none.
///
/// None with `image` off. The endpoint is `OPENROUTER_BASE_URL` when the host
/// answers one, and the models are the `image_model` and `image_models`
/// settings'.
///
/// # Errors
///
/// [`NoImage`] with `image` on and no key, or a key or base URL the host
/// could not read. [`build`](fn@crate::build) warns and goes on without
/// GenerateImage.
pub(crate) fn image_options(
    s: &Settings,
    keys: &dyn KeySource,
) -> Result<Option<GenerateImageOptions>, NoImage> {
    if !s.image {
        return Ok(None);
    }
    let key = read_key(keys, "OPENROUTER_API_KEY")
        .map_err(NoImage::Unreadable)?
        .ok_or(NoImage::NoKey)?;
    let base_url = openrouter_base_url(keys).map_err(NoImage::Unreadable)?;
    let opts = GenerateImageOptions::new(key).with_base_url(base_url);
    // Unset, each is the tool's own.
    let model = s
        .image_model
        .clone()
        .unwrap_or_else(|| opts.model().to_string());
    let others = s
        .image_models
        .clone()
        .unwrap_or_else(|| opts.models().to_vec());
    Ok(Some(opts.with_models(model, others)))
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;
