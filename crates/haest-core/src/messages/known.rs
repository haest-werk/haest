//! Lists a newer haest may add kinds of entry to (an answer's parts, a tool
//! change's changes, a message's media), read so an entry of a kind this
//! haest does not know is left out and the rest kept (RS-INT-11): no kind
//! this haest knows is safe to take it as. An entry with no kind, or one of
//! a known kind that does not read, is still refused.

use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeOwned, value::MapDeserializer},
};
use serde_json::Value;

use super::{MediaKind, MediaPart};

/// A message's media, a part of a kind a newer haest added left out: a
/// model sent it as another kind would refuse it or misread it.
pub(crate) fn known_media<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<MediaPart>, D::Error> {
    kept(d, |part| {
        part.get("kind")
            .and_then(Value::as_str)
            .is_none_or(|kind| kind.parse::<MediaKind>().is_ok())
    })
}

/// A list of `type`-tagged entries (an answer's [`AssistantPart`]s, a
/// [`ToolChange`] list), an entry of a `type` that `T` has no variant for
/// left out.
///
/// [`AssistantPart`]: super::AssistantPart
/// [`ToolChange`]: super::ToolChange
pub(crate) fn known_types<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    kept(d, |entry| {
        entry
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(|tag| has_variant::<T>("type", tag))
    })
}

/// The ids of the calls a `message` record's answer holds that this haest
/// leaves out (parts of a `type` [`AssistantPart`] has no variant for),
/// read from the record's JSON: their results go with them.
///
/// [`AssistantPart`]: super::AssistantPart
pub(crate) fn left_out_calls(record: &Value) -> impl Iterator<Item = &str> {
    let answer = (record.get("message")).filter(|m| m.get("role") == Some(&"assistant".into()));
    let parts = answer
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array);
    let left_out = |part: &&Value| {
        (part.get("type").and_then(Value::as_str))
            .is_some_and(|tag| !has_variant::<super::AssistantPart>("type", tag))
    };
    (parts.into_iter().flatten().filter(left_out)).filter_map(|part| part.get("id")?.as_str())
}

/// The entries of a list that `known` keeps, each read as a `T`.
fn kept<'de, D, T>(d: D, known: impl Fn(&Value) -> bool) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Vec::<Value>::deserialize(d)?
        .into_iter()
        .filter(known)
        .map(|entry| T::deserialize(entry).map_err(de::Error::custom))
        .collect()
}

/// Whether `T`, an enum tagged by the key `key`, has a variant tagged
/// `tag`. Asked of `T`'s own serde: it reads a tag it has no variant for as
/// [`unknown_variant`](de::Error::unknown_variant), and every other way a
/// lone tag fails to read (a variant's missing fields) is another error, so
/// no list of the tags is kept beside the enum.
pub(crate) fn has_variant<T: DeserializeOwned>(key: &str, tag: &str) -> bool {
    let lone_tag = MapDeserializer::<_, Probe>::new(std::iter::once((key, tag)));
    !matches!(T::deserialize(lone_tag), Err(Probe::NoVariant))
}

/// What [`has_variant`] learns from a lone tag's failure to read.
#[derive(Debug)]
enum Probe {
    /// No variant has the tag.
    NoVariant,
    /// Any other failure: the tag named a variant.
    Other,
}

impl fmt::Display for Probe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoVariant => "no variant has this tag",
            Self::Other => "the tag names a variant",
        })
    }
}

impl std::error::Error for Probe {}

impl de::Error for Probe {
    fn custom<M: fmt::Display>(_: M) -> Self {
        Self::Other
    }

    fn unknown_variant(_: &str, _: &'static [&'static str]) -> Self {
        Self::NoVariant
    }
}
