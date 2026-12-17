//! A built provider and what it was built from: a value the key source
//! answers differently now (a key the host renewed) builds it again. And
//! what the registry keeps of each name's last resolve.

use std::sync::{Arc, Mutex};

use haest_core::{KeySource, ModelError, ProviderRef};

use super::ProviderRegistry;

/// What a build asked the key source, and what it answered.
type Asked = Vec<(String, Option<String>)>;

/// What the last resolve of a provider's name left, by name.
#[derive(Clone)]
pub(super) enum Kept {
    /// The provider it built.
    Built(Arc<Built>),
    /// The build found the key it names missing. Only
    /// [`peek_model_spec_for`](haest_core::ModelResolver::peek_model_spec_for)
    /// goes by it, to pass the provider over as a resolve would without
    /// asking again; a resolve always asks again.
    NoKey(String),
}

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

    /// Whether the build was handed the key `name`.
    pub(super) fn had(&self, name: &str) -> bool {
        (self.from.iter()).any(|(asked, answer)| asked == name && answer.is_some())
    }
}

impl ProviderRegistry {
    /// The provider the last resolve of `name` built, if it built one.
    pub(super) fn kept(&self, name: &str) -> Option<Arc<Built>> {
        match self.built().get(name) {
            Some(Kept::Built(b)) => Some(b.clone()),
            _ => None,
        }
    }

    /// `built` kept for `name`, and its provider; or the provider another
    /// resolve kept since this one found `was` there, the one every spec
    /// shares then.
    pub(super) fn keep(&self, name: &str, was: Option<&Arc<Built>>, built: Built) -> ProviderRef {
        let mut map = self.built();
        if let Some(Kept::Built(b)) = map.get(name)
            && newer(was, b)
        {
            return b.provider.clone();
        }
        let provider = built.provider.clone();
        map.insert(name.to_string(), Kept::Built(Arc::new(built)));
        provider
    }

    /// `name`'s build failed with `e`: the provider built before (`was`)
    /// is let go, as the key source no longer answers what built it, and a
    /// missing key is kept for `peek_model_spec_for`. One another resolve built
    /// since stays.
    pub(super) fn failed(&self, name: &str, was: Option<&Arc<Built>>, e: &ModelError) {
        let mut map = self.built();
        if let Some(Kept::Built(b)) = map.get(name)
            && newer(was, b)
        {
            return;
        }
        match e {
            ModelError::MissingKey { key, .. } => {
                map.insert(name.to_string(), Kept::NoKey(key.clone()))
            }
            _ => map.remove(name),
        };
    }
}

/// Whether `now`, the provider the cache holds, is newer than the one a
/// resolve found there (`was`): two resolves of one name may both build.
fn newer(was: Option<&Arc<Built>>, now: &Arc<Built>) -> bool {
    was.is_none_or(|w| !Arc::ptr_eq(w, now))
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
