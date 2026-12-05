//! [`CustomProviders`]: providers.json's entries by name, and
//! [`load_custom_providers`], which reads the file.

use std::{collections::BTreeMap, fmt, path::Path};

use haest_core::fs::{Fs, read_text_if_present};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::CustomProviderConfig;
use crate::registry::{EntryProblem, ProvidersFileError};

/// providers.json's entries by name.
///
/// An entry read from JSON (`serde_json::from_str` reads a providers.json
/// text straight into one; [`load_custom_providers`] reads the file) is
/// checked when its provider is first resolved, so one bad entry blocks only
/// itself. An entry a host builds in Rust ([`with_entry`](Self::with_entry),
/// [`insert`](Self::insert), `collect`) is a [`CustomProviderConfig`]
/// already.
///
/// Its Debug output names the entries and shows none of them: an entry may
/// hold its `apiKey`.
///
/// ```
/// use haest_providers::{CustomProviderConfig, CustomProviders, EntryProblem};
///
/// # fn main() -> Result<(), serde_json::Error> {
/// let file: CustomProviders = serde_json::from_str(
///     r#"{"local": {"baseURL": "http://localhost:1234/v1"}, "bad": {"type": "anthropc"}}"#,
/// )?;
/// let custom = file.with_entry("gateway", CustomProviderConfig::anthropic("https://gw"));
/// assert_eq!(custom.names().collect::<Vec<_>>(), ["bad", "gateway", "local"]);
/// assert!(matches!(custom.get("bad"), Some(Err(EntryProblem::UnknownType(_)))));
/// assert!(matches!(custom.get("local"), Some(Ok(_))));
/// assert!(custom.get("nope").is_none());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default, PartialEq)]
pub struct CustomProviders {
    entries: BTreeMap<String, Entry>,
}

/// One entry, as it was handed in.
#[derive(Clone, PartialEq)]
enum Entry {
    /// Read from JSON: checked on its first resolve.
    Json(Value),
    /// Built in Rust.
    Config(CustomProviderConfig),
}

impl CustomProviders {
    /// No entries.
    pub fn new() -> Self {
        Self::default()
    }

    /// These entries and `config` as the entry `name` (in place of one of
    /// that name).
    #[must_use]
    pub fn with_entry(mut self, name: impl Into<String>, config: CustomProviderConfig) -> Self {
        self.insert(name, config);
        self
    }

    /// `config` as the entry `name`, in place of one of that name.
    pub fn insert(&mut self, name: impl Into<String>, config: CustomProviderConfig) {
        self.entries.insert(name.into(), Entry::Config(config));
    }

    /// The entry `name`, checked; None when there is none.
    ///
    /// # Errors
    ///
    /// Inside the `Some`: the [`EntryProblem`] of an entry read from JSON
    /// that cannot be used ([`CustomProviderConfig::from_json`]).
    pub fn get(&self, name: &str) -> Option<Result<CustomProviderConfig, EntryProblem>> {
        Some(match self.entries.get(name)? {
            Entry::Json(raw) => CustomProviderConfig::from_json(raw),
            Entry::Config(config) => Ok(config.clone()),
        })
    }

    /// Whether there is an entry `name`.
    pub fn contains(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// Whether the entry `name` was read from JSON (a providers.json text),
    /// not built in Rust.
    pub(in crate::registry) fn is_json(&self, name: &str) -> bool {
        matches!(self.entries.get(name), Some(Entry::Json(_)))
    }

    /// The entries' names, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// How many entries there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Entries read from JSON, checked when each is first resolved.
    fn from_json_entries(entries: impl IntoIterator<Item = (String, Value)>) -> Self {
        let entries = entries
            .into_iter()
            .map(|(name, raw)| (name, Entry::Json(raw)))
            .collect();
        Self { entries }
    }
}

/// The names only: an entry may hold its `apiKey`.
impl fmt::Debug for CustomProviders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CustomProviders")
            .field(&self.names().collect::<Vec<_>>())
            .finish()
    }
}

/// A providers.json text: an object of entries by name, each checked when its
/// provider is first resolved.
impl<'de> Deserialize<'de> for CustomProviders {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let entries = BTreeMap::<String, Value>::deserialize(de)?;
        Ok(Self::from_json_entries(entries))
    }
}

impl<K: Into<String>> FromIterator<(K, CustomProviderConfig)> for CustomProviders {
    fn from_iter<I: IntoIterator<Item = (K, CustomProviderConfig)>>(entries: I) -> Self {
        let mut out = Self::new();
        out.extend(entries);
        out
    }
}

impl<K: Into<String>> Extend<(K, CustomProviderConfig)> for CustomProviders {
    fn extend<I: IntoIterator<Item = (K, CustomProviderConfig)>>(&mut self, entries: I) {
        for (name, config) in entries {
            self.insert(name, config);
        }
    }
}

/// The raw entries of `<config_dir>/providers.json`, read through `fs`; empty
/// when there is none. A loader's helper: the registry is handed the result.
///
/// The entries are not checked here (see [`CustomProviders`]).
///
/// # Errors
///
/// A [`ProvidersFileError`] naming the file when it exists but cannot be read,
/// is not valid JSON, or its top level is not a JSON object.
///
/// # Examples
///
/// ```
/// use std::path::Path;
///
/// use haest_core::fs::MemFs;
/// use haest_providers::load_custom_providers;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_providers::ProvidersFileError> {
/// let fs = MemFs::from_files([(
///     "/home/me/.config/haest/providers.json",
///     r#"{"local": {"type": "openai", "baseURL": "http://localhost:1234/v1"}}"#,
/// )]);
/// let custom = load_custom_providers(&fs, Path::new("/home/me/.config/haest")).await?;
/// assert!(custom.contains("local"));
///
/// let none = load_custom_providers(&fs, Path::new("/elsewhere")).await?;
/// assert!(none.is_empty());
/// # Ok(())
/// # }
/// ```
pub async fn load_custom_providers(
    fs: &dyn Fs,
    config_dir: &Path,
) -> Result<CustomProviders, ProvidersFileError> {
    let path = config_dir.join("providers.json");
    let text = match read_text_if_present(fs, &path).await {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(CustomProviders::new()),
        Err(source) => return Err(ProvidersFileError::Read { path, source }),
    };
    let parsed: Value = match serde_json::from_str(&text) {
        Ok(parsed) => parsed,
        Err(source) => return Err(ProvidersFileError::Parse { path, source }),
    };
    match parsed {
        Value::Object(map) => Ok(CustomProviders::from_json_entries(map)),
        _ => Err(ProvidersFileError::NotAnObject { path }),
    }
}
