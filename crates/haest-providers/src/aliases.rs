//! Model aliases: a short name (`haiku`, `glm`) for a model, turned into
//! the `provider:model` spec of a provider the host can use
//! ([`ProviderRegistry`](crate::ProviderRegistry)'s
//! [`model_spec_for`](haest_core::ModelResolver::model_spec_for)).

mod builtin;
mod pick;
#[cfg(test)]
mod tests;

use std::{
    fmt,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use haest_core::{
    error::report,
    provider::{ModelError, ModelResolver, parse_model_spec},
};

pub(crate) use pick::{Aliases, candidates, words};

use crate::Catalog;

/// The model aliases a [`ProviderRegistry`](crate::ProviderRegistry)
/// resolves, and the order it prefers providers in.
///
/// Every alias names one model, on each provider that serves it, in an
/// order of preference; the first of those providers the registry can use
/// (it has the key: a built-in's, or the `apiKeyEnv` a providers.json
/// entry names; an entry that names none can always be used) is the one
/// the alias stands for.
///
/// - **haest's own** (`haiku`, `sonnet`, `opus`, `fable`, `sol`, `grok`,
///   `glm`, `kimi`, `ergo`, ... : [`ModelAliases::aliases`] lists them)
///   each name a family and a tier of the [`Catalog`]: the
///   newest generation of it, so an alias follows a new model the day its
///   row lands. Its specs are every catalog row of that model, best first:
///   the newest generation, then the provider the conversation is on, then
///   the provider order.
/// - **The user's** ([`set_alias`](Self::set_alias)) name specs in the
///   user's own order of preference (after the provider the conversation is
///   on). One with the name of one of haest's replaces it.
/// - **A model id** the catalog has (`glm-5.4`, `claude-haiku-5-5`,
///   `anthropic/claude-haiku-5.5`), without its provider, is a name too:
///   that model on each provider that serves it.
///
/// The provider order ([`set_provider_order`](Self::set_provider_order))
/// lists the providers to prefer, best first; the rest follow in haest's
/// own order: the direct APIs (`anthropic`, `openai`, `mistral`,
/// `paperinstruments`), then `openrouter`, then every other one by name.
///
/// Cloning is cheap, and the clones are one set of aliases: an alias set or
/// removed on one is set or removed on every registry holding a clone.
///
/// # Examples
///
/// ```
/// use haest_core::error::BoxError;
/// use haest_providers::ModelAliases;
///
/// # fn main() -> Result<(), BoxError> {
/// let aliases = ModelAliases::new();
/// aliases.set_provider_order(["openrouter"]);
/// aliases.set_alias("fast", ["anthropic:claude-haiku-5-5", "openrouter:anthropic/claude-haiku-5.5"])?;
/// let fast = aliases.alias("fast").ok_or("no fast")?;
/// assert_eq!(fast.specs()[0], "anthropic:claude-haiku-5-5");
/// // haest's own: Haiku on every provider, OpenRouter first as ordered.
/// let haiku = aliases.alias("haiku").ok_or("no haiku")?;
/// assert_eq!(haiku.specs()[0], "openrouter:anthropic/claude-haiku-5.5");
/// assert!(aliases.remove_alias("fast"));
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct ModelAliases(
    /// Shared by the clones and changed through `&self`: `/alias` changes
    /// the aliases of every agent of the conversation at once.
    Arc<RwLock<Aliases>>,
);

impl ModelAliases {
    /// haest's own aliases, none of the user's, haest's provider order.
    pub fn new() -> Self {
        Self::default()
    }

    /// Prefer `providers` in this order (best first) over haest's own, on
    /// every clone; a provider not listed follows in haest's order.
    pub fn set_provider_order(&self, providers: impl IntoIterator<Item = impl Into<String>>) {
        self.write().order = providers.into_iter().map(Into::into).collect();
    }

    /// Make `name` stand for `specs`, best first, on every clone; it
    /// replaces a user alias of that name and hides one of haest's.
    ///
    /// # Errors
    ///
    /// [`AliasError`] when `name` is empty or has a `:` or a space in it, a
    /// spec is not `provider:model`, or there is none: then nothing changes.
    pub fn set_alias(
        &self,
        name: impl Into<String>,
        specs: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<(), AliasError> {
        let name = name.into();
        if name.is_empty() || name.contains(|c: char| c == ':' || c.is_whitespace()) {
            return Err(AliasError::BadName { name });
        }
        let specs: Vec<String> = specs.into_iter().map(Into::into).collect();
        if specs.is_empty() {
            return Err(AliasError::NoSpecs { name });
        }
        if let Some(spec) = specs.iter().find(|s| parse_model_spec(s).is_err()) {
            let spec = spec.clone();
            return Err(AliasError::BadSpec { name, spec });
        }
        let mut inner = self.write();
        // One alias a name, whatever its case: `FAST` replaces `fast`.
        if let Some(was) = pick::user_name(&inner, &name).cloned() {
            inner.user.remove(&was);
        }
        inner.user.insert(name, specs);
        Ok(())
    }

    /// Take the user's alias `name` away on every clone (one of haest's of
    /// that name shows again). False when the user has none by that name.
    pub fn remove_alias(&self, name: &str) -> bool {
        let mut inner = self.write();
        let Some(name) = pick::user_name(&inner, name).cloned() else {
            return false;
        };
        inner.user.remove(&name).is_some()
    }

    /// The alias `name` (in any case) as it stands, its specs in the order
    /// of preference for a conversation on no provider yet; None when there
    /// is none.
    pub fn alias(&self, name: &str) -> Option<Alias> {
        let inner = self.read();
        let specs = pick::alias_specs(Catalog::builtin(), &inner, name, None)?;
        let user = pick::user_name(&inner, name);
        Some(Alias {
            name: user.map_or_else(|| name.to_ascii_lowercase(), Clone::clone),
            user: user.is_some(),
            specs,
        })
    }

    /// Every alias, haest's and the user's, by name.
    pub fn aliases(&self) -> Vec<Alias> {
        // The names first, the lock let go: `alias` takes it again.
        let names = pick::names(&self.read());
        names.iter().filter_map(|name| self.alias(name)).collect()
    }

    /// Every alias with the spec it stands for now over `models` (or why
    /// none can be used), on the provider of `current` (a spec) where that
    /// one serves it. A spec counts only where `models` also resolves it: a
    /// resolver that knows no names hands each one back as it is, and
    /// serves none of them.
    pub fn resolved(
        &self,
        models: &(impl ModelResolver + ?Sized),
        current: Option<&str>,
    ) -> ResolvedAliases {
        let aliases = self.aliases().into_iter();
        let now = |a: Alias| {
            let spec = Self::runs_on(models, a.name(), current);
            (a, spec)
        };
        ResolvedAliases(aliases.map(now).collect())
    }

    /// The spec `name` runs on now over `models`, what `/model <name>`
    /// switches to and [`resolved`](Self::resolved) finds for each alias:
    /// its [`model_spec_for`](ModelResolver::model_spec_for), where
    /// `models` also resolves it. It may block as both do (a key read);
    /// [`peek_model_spec`](ModelResolver::peek_model_spec) tells it without,
    /// where it can.
    ///
    /// # Errors
    ///
    /// The [`ModelError`] of either.
    pub fn runs_on(
        models: &(impl ModelResolver + ?Sized),
        name: &str,
        current: Option<&str>,
    ) -> Result<String, ModelError> {
        let spec = models.model_spec_for(name, current)?;
        models.resolve(&spec)?;
        Ok(spec)
    }

    /// The providers listed to prefer, best first.
    pub fn provider_order(&self) -> Vec<String> {
        self.read().order.clone()
    }

    /// A copy of what the aliases are now.
    pub(crate) fn snapshot(&self) -> Aliases {
        self.read().clone()
    }

    // Nothing panics while holding the lock, so a poisoned one still holds
    // whole maps.
    fn read(&self) -> RwLockReadGuard<'_, Aliases> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Aliases> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for ModelAliases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.read();
        f.debug_struct("ModelAliases")
            .field("user", &inner.user)
            .field("provider_order", &inner.order)
            .finish()
    }
}

/// One alias, as [`ModelAliases::alias`] shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    name: String,
    user: bool,
    specs: Vec<String>,
}

impl Alias {
    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the user set it ([`ModelAliases::set_alias`]); false for
    /// one of haest's own.
    pub fn is_user(&self) -> bool {
        self.user
    }

    /// The specs it may stand for, best first: the first a registry can
    /// use is the one.
    pub fn specs(&self) -> &[String] {
        &self.specs
    }
}

/// Every alias and what it stands for now, as [`ModelAliases::resolved`]
/// found it. Shown, it is a line each: the name, the spec or why none can
/// be used, and `(yours)` on the user's own.
#[derive(Debug)]
pub struct ResolvedAliases(Vec<(Alias, Result<String, ModelError>)>);

impl ResolvedAliases {
    /// Each alias with its spec, or why it cannot be used, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&Alias, &Result<String, ModelError>)> {
        self.0.iter().map(|(a, now)| (a, now))
    }

    /// The names of the aliases that can be used now, by name.
    pub fn usable(&self) -> impl Iterator<Item = &str> {
        self.iter()
            .filter(|(_, now)| now.is_ok())
            .map(|(a, _)| a.name())
    }
}

impl fmt::Display for ResolvedAliases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let width = self
            .0
            .iter()
            .map(|(a, _)| a.name().len())
            .max()
            .unwrap_or(0);
        for (alias, now) in &self.0 {
            let yours = if alias.is_user() { "  (yours)" } else { "" };
            let now = match now {
                Ok(spec) => spec.clone(),
                Err(e) => format!("- {}", report(e)),
            };
            writeln!(f, "  {:<width$}  {now}{yours}", alias.name())?;
        }
        Ok(())
    }
}

/// Why [`ModelAliases::set_alias`] refused an alias.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AliasError {
    /// The name is empty or has a `:` or a space in it (a spec is never an
    /// alias).
    #[error("alias name \"{name}\" must be one word without a `:`")]
    BadName {
        /// The name, as given.
        name: String,
    },
    /// A spec it names is not `provider:model`.
    #[error("alias \"{name}\": \"{spec}\" is not <provider>:<model>")]
    BadSpec {
        /// The alias.
        name: String,
        /// The spec, as given.
        spec: String,
    },
    /// It names no spec at all.
    #[error("alias \"{name}\" names no model")]
    NoSpecs {
        /// The alias.
        name: String,
    },
}
