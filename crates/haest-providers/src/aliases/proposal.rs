//! The aliases haest proposes (`catalog/aliases.json`, published at
//! `catalog_url`): `{"format": 1, "aliases": {"opus": {"family":
//! "anthropic", "tier": "opus"}, ...}}`. haest compiles none of them in;
//! `haest models aliases --adopt` downloads them and writes them into the
//! user's config.toml.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{AliasError, ModelAliases, ModelSelector};

/// The aliases.json `format` this haest reads. One without a `format` is
/// format 1.
const FORMAT: u32 = 1;

/// Why [`proposed_aliases`] refused an aliases.json.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProposalError {
    /// Its `format` is a later one than this haest reads: a newer haest
    /// reads it.
    #[error(
        "aliases.json is format {format}, and this haest reads format {supported}: a newer haest reads it"
    )]
    NewerFormat {
        /// The file's `format`.
        format: u32,
        /// The one this haest reads.
        supported: u32,
    },
    /// It is not JSON of the proposal's shape.
    #[error("not haest's alias proposal")]
    Parse {
        /// Where the JSON broke, or what it lacks.
        #[source]
        source: serde_json::Error,
    },
    /// It proposes two names that differ only in case (`Opus`, `opus`):
    /// haest reads a name in any case as one alias, so one of them would
    /// silently replace the other.
    #[error("it proposes both {name} and {again}, one alias to haest")]
    SameName {
        /// The first of them, in the file's sorted order.
        name: String,
        /// The other.
        again: String,
    },
    /// One of its aliases is one haest refuses (a name with a space, an
    /// empty family).
    #[error("it proposes an alias haest refuses")]
    Refused {
        /// Which, and why.
        #[source]
        source: AliasError,
    },
}

#[derive(Deserialize)]
struct Head {
    #[serde(default = "first_format")]
    format: u32,
}

fn first_format() -> u32 {
    1
}

#[derive(Deserialize)]
struct File {
    aliases: BTreeMap<String, Proposed>,
}

/// One proposed alias. Keys it does not know are passed over: a later
/// proposal of the same format may say more of an alias than this haest
/// reads.
#[derive(Deserialize)]
struct Proposed {
    family: String,
    #[serde(default)]
    tier: Option<String>,
}

/// An aliases.json's aliases, by name, each checked as
/// [`ModelAliases::set_selector_alias`] takes it: of a `format` this haest
/// reads, every alias one it takes, or none.
///
/// # Errors
///
/// A [`ProposalError`] saying why it is not.
pub fn proposed_aliases(json: &str) -> Result<Vec<(String, ModelSelector)>, ProposalError> {
    let parse = |source| ProposalError::Parse { source };
    let head: Head = serde_json::from_str(json).map_err(parse)?;
    if head.format > FORMAT {
        let (format, supported) = (head.format, FORMAT);
        return Err(ProposalError::NewerFormat { format, supported });
    }
    let file: File = serde_json::from_str(json).map_err(parse)?;
    let check = ModelAliases::new();
    let mut proposed: Vec<(String, ModelSelector)> = Vec::with_capacity(file.aliases.len());
    for (name, Proposed { family, tier }) in file.aliases {
        let same = proposed.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name));
        if let Some((first, _)) = same {
            let (name, again) = (first.clone(), name);
            return Err(ProposalError::SameName { name, again });
        }
        let selector = match tier {
            Some(tier) => ModelSelector::new(family).with_tier(tier),
            None => ModelSelector::new(family),
        };
        (check.set_selector_alias(name.clone(), selector.clone()))
            .map_err(|source| ProposalError::Refused { source })?;
        proposed.push((name, selector));
    }
    Ok(proposed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The proposal haest publishes reads whole; a key of an alias this
    /// haest does not know is passed over; a later format, a bad alias or
    /// a file that is no proposal is refused as such.
    #[test]
    fn a_proposal_is_read_whole_or_refused_with_why() {
        let published = include_str!("../../catalog/aliases.json");
        assert!(proposed_aliases(published).unwrap().len() > 10);
        let more = r#"{"format": 1, "aliases": {"opus": {"family": "anthropic", "tier": "opus", "since": 4}}}"#;
        let opus = ModelSelector::new("anthropic").with_tier("opus");
        assert_eq!(proposed_aliases(more).unwrap(), [("opus".into(), opus)]);
        let later = r#"{"format": 2, "aliases": "a new shape"}"#;
        assert!(matches!(
            proposed_aliases(later),
            Err(ProposalError::NewerFormat {
                format: 2,
                supported: 1
            })
        ));
        let bad = r#"{"aliases": {"two words": {"family": "a"}}}"#;
        assert!(matches!(
            proposed_aliases(bad),
            Err(ProposalError::Refused { .. })
        ));
        let twice = r#"{"aliases": {"Opus": {"family": "a"}, "opus": {"family": "a"}}}"#;
        assert!(matches!(
            proposed_aliases(twice),
            Err(ProposalError::SameName { name, again }) if name == "Opus" && again == "opus"
        ));
        let flat = r#"{"opus": {"family": "anthropic"}}"#;
        assert!(matches!(
            proposed_aliases(flat),
            Err(ProposalError::Parse { .. })
        ));
    }
}
