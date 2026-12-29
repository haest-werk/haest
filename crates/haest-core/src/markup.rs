//! Text from outside haest in the tags a model reads.

/// `text` as the value of a tag's attribute in double quotes: `"`, `<` and
/// `>` as entities, so it can leave neither the attribute nor the tag.
pub fn attribute(text: &str) -> String {
    text.replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
