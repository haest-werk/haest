//! A built provider and what it was built from: a value the key source
//! answers differently now (a key the host renewed) builds it again.

use std::sync::Mutex;

use haest_core::{KeySource, ProviderRef};

/// What a build asked the key source, and what it answered.
type Asked = Vec<(String, Option<String>)>;

/// A provider, and every name its build asked the key source for with the
/// answer it got (its key, its base URL).
pub(super) struct Built {
    pub(super) provider: ProviderRef,
    from: Asked,
}

impl Built {
    /// Whether `keys` still answers every name as it did for the build.
    pub(super) fn current(&self, keys: &dyn KeySource) -> bool {
        self.from.iter().all(|(name, was)| keys.key(name) == *was)
    }
}

/// A key source that remembers what it answered, to make a [`Built`].
pub(super) struct Recording<'a> {
    keys: &'a dyn KeySource,
    asked: Mutex<Asked>,
}

impl<'a> Recording<'a> {
    pub(super) fn new(keys: &'a dyn KeySource) -> Self {
        Self {
            keys,
            asked: Mutex::default(),
        }
    }

    /// `provider`, built from what this source answered.
    pub(super) fn built(self, provider: ProviderRef) -> Built {
        let from = self.asked.into_inner().unwrap_or_else(|e| e.into_inner());
        Built { provider, from }
    }
}

#[warn(clippy::missing_trait_methods)]
impl KeySource for Recording<'_> {
    fn key(&self, name: &str) -> Option<String> {
        let answer = self.keys.key(name);
        let mut asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        if !asked.iter().any(|(n, _)| n == name) {
            asked.push((name.to_string(), answer.clone()));
        }
        answer
    }

    fn why_none(&self, name: &str) -> Option<String> {
        self.keys.why_none(name)
    }
}
