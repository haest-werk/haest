//! [`Alias`] and [`ResolvedAliases`], the aliases as a host shows them, and
//! [`AliasError`], why one was refused.

use std::fmt;

use haest_core::{error::report, provider::ModelError};

#[cfg(doc)]
use super::{ModelAliases, ModelSelector};

/// One alias, as [`ModelAliases::alias`] shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    pub(super) name: String,
    pub(super) specs: Vec<String>,
}

impl Alias {
    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The specs it may stand for, best first: the first a registry can
    /// use is the one.
    pub fn specs(&self) -> &[String] {
        &self.specs
    }
}

/// Every alias and what it stands for now, as [`ModelAliases::resolved`]
/// found it. Shown, it is a line each: the name, then the spec or why none
/// can be used.
#[derive(Debug)]
pub struct ResolvedAliases(pub(super) Vec<(Alias, Result<String, ModelError>)>);

impl ResolvedAliases {
    /// Each alias with its spec, or why it cannot be used, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&Alias, &Result<String, ModelError>)> {
        self.0.iter().map(|(a, now)| (a, now))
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
            let now = match now {
                Ok(spec) => spec.clone(),
                Err(e) => format!("- {}", report(e)),
            };
            writeln!(f, "  {:<width$}  {now}", alias.name())?;
        }
        Ok(())
    }
}

/// Why [`ModelAliases::set_alias`] or
/// [`set_selector_alias`](ModelAliases::set_selector_alias) refused an alias.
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
    /// Its [`ModelSelector`]'s family, or the tier it names, is empty.
    #[error("alias \"{name}\" names an empty family or tier")]
    EmptySelector {
        /// The alias.
        name: String,
    },
}

/// `name`, when it may be an alias: one word, without a `:` (a spec is
/// never an alias).
pub(super) fn checked_name(name: String) -> Result<String, AliasError> {
    if name.is_empty() || name.contains(|c: char| c == ':' || c.is_whitespace()) {
        return Err(AliasError::BadName { name });
    }
    Ok(name)
}
