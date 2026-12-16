//! `model_aliases` and `provider_order`: the user's model aliases, and the
//! providers an alias prefers, made into haest-providers' [`ModelAliases`]
//! ([`crate::Loaded::aliases`]).

use std::collections::BTreeMap;

use haest_providers::ModelAliases;
use serde::{Deserialize, Serialize};

use crate::fields::Raw;

/// The `model_aliases` table as written: each alias's specs, best first.
/// A later layer's alias replaces an earlier layer's of that name whole
/// (its specs are a list of preference, never appended to).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelAliasTable(BTreeMap<String, Specs>);

/// One alias's value: one spec, or a list of them, best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum Specs {
    One(String),
    Many(Vec<String>),
}

impl Specs {
    fn list(&self) -> &[String] {
        match self {
            Specs::One(spec) => std::slice::from_ref(spec),
            Specs::Many(specs) => specs,
        }
    }
}

impl ModelAliasTable {
    /// Each alias and its specs, best first, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.0
            .iter()
            .map(|(name, specs)| (name.as_str(), specs.list()))
    }

    /// Whether it names no alias.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Raw for ModelAliasTable {
    fn to_raw(&self) -> Option<String> {
        crate::table::to_raw(self)
    }
    fn from_raw(raw: &str) -> Result<Self, String> {
        crate::table::merged(&Self::default(), raw)
    }
    fn over(&self, raw: &str) -> Result<Self, String> {
        let mut merged = self.clone();
        merged.0.extend(Self::from_raw(raw)?.0);
        Ok(merged)
    }
}

/// haest-providers' aliases from the settings: `order` first among the
/// providers, then each alias of `table`. An alias it refuses (a name with
/// a `:`, a spec that is not `provider:model`) is a note, and left out.
pub(crate) fn model_aliases(
    table: &ModelAliasTable,
    order: &[String],
    notes: &mut Vec<String>,
) -> ModelAliases {
    let aliases = ModelAliases::new();
    aliases.set_provider_order(order.iter().cloned());
    for (name, specs) in table.iter() {
        if let Err(e) = aliases.set_alias(name, specs.iter().cloned()) {
            notes.push(format!("model_aliases: {e}, ignoring it"));
        }
    }
    aliases
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_one_spec_or_a_list_and_a_later_layer_replaces_it_whole() {
        let file = ModelAliasTable::from_raw(
            "fast = \"anthropic:claude-haiku-5-5\"\nbig = [\"a:x\", \"b:y\"]",
        )
        .unwrap();
        let flag = file.over("{ big = [\"c:z\"] }").unwrap();
        let got: Vec<_> = flag.iter().collect();
        assert_eq!(
            got,
            [
                ("big", &["c:z".to_string()][..]),
                ("fast", &["anthropic:claude-haiku-5-5".to_string()][..]),
            ]
        );
        assert!(ModelAliasTable::from_raw("fast = 1").is_err());
        let back = ModelAliasTable::from_raw(&flag.to_raw().unwrap()).unwrap();
        assert_eq!(back, flag);
    }

    #[test]
    fn a_bad_alias_is_a_note_and_the_rest_are_kept() {
        let table = ModelAliasTable::from_raw("fast = \"haiku\"\nok = \"a:b\"").unwrap();
        let mut notes = Vec::new();
        let aliases = model_aliases(&table, &["openrouter".into()], &mut notes);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(aliases.alias("fast").is_none());
        assert_eq!(aliases.alias("ok").unwrap().specs(), ["a:b"]);
        assert_eq!(aliases.provider_order(), ["openrouter"]);
    }
}
