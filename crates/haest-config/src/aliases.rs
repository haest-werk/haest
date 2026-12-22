//! `model_aliases` and `provider_order`: the user's model aliases, and the
//! providers an alias prefers, made into haest-providers' [`ModelAliases`]
//! ([`crate::Loaded::aliases`]).

use std::collections::BTreeMap;

use haest_providers::{ModelAliases, ModelSelector};
use serde::{Deserialize, Serialize};

use crate::fields::Raw;

/// The `model_aliases` table as written: each alias's specs, best first,
/// or the family and tier of the catalog it names (`{ family = "google",
/// tier = "carbon" }`). A later layer's alias replaces an earlier layer's
/// of that name whole (its specs are a list of preference, never appended
/// to).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelAliasTable(BTreeMap<String, Specs>);

/// One alias's value: one spec, a list of them, best first, or a family
/// and a tier of the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum Specs {
    One(String),
    Many(Vec<String>),
    Selector(ModelSelector),
}

impl ModelAliasTable {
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
/// a `:`, a spec that is not `provider:model`, an empty family) is a note,
/// and left out.
pub(crate) fn model_aliases(
    table: &ModelAliasTable,
    order: &[String],
    notes: &mut Vec<String>,
) -> ModelAliases {
    let aliases = ModelAliases::new();
    aliases.set_provider_order(order.iter().cloned());
    for (name, value) in &table.0 {
        let set = match value {
            Specs::One(spec) => aliases.set_alias(name, [spec]),
            Specs::Many(specs) => aliases.set_alias(name, specs),
            Specs::Selector(selector) => aliases.set_selector_alias(name, selector.clone()),
        };
        if let Err(e) = set {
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
        let aliases = model_aliases(&flag, &[], &mut Vec::new());
        assert_eq!(aliases.alias("big").unwrap().specs(), ["c:z"]);
        let fast = aliases.alias("fast").unwrap();
        assert_eq!(fast.specs(), ["anthropic:claude-haiku-5-5"]);
        assert!(ModelAliasTable::from_raw("fast = 1").is_err());
        let back = ModelAliasTable::from_raw(&flag.to_raw().unwrap()).unwrap();
        assert_eq!(back, flag);
    }

    /// `{ family, tier }` names the catalog's newest row of that model,
    /// beside an alias of specs; a key a selector does not take is refused.
    #[test]
    fn an_alias_may_name_a_family_and_tier_instead_of_specs() {
        let table = ModelAliasTable::from_raw(
            "opus = { family = \"anthropic\", tier = \"opus\" }\nfast = \"a:b\"",
        )
        .unwrap();
        let mut notes = Vec::new();
        let aliases = model_aliases(&table, &[], &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        let opus = aliases.alias("opus").unwrap();
        let newest = (haest_providers::Catalog::builtin().models())
            .filter(|m| m.spec.starts_with("anthropic:") && m.tier.as_deref() == Some("opus"))
            .max_by(|a, b| a.generation.partial_cmp(&b.generation).unwrap())
            .unwrap();
        assert_eq!(opus.specs()[0], newest.spec);
        assert_eq!(aliases.alias("fast").unwrap().specs(), ["a:b"]);
        let back = ModelAliasTable::from_raw(&table.to_raw().unwrap()).unwrap();
        assert_eq!(back, table);
        assert!(ModelAliasTable::from_raw("x = { family = \"a\", size = 1 }").is_err());
        let empty = ModelAliasTable::from_raw("x = { family = \"\" }").unwrap();
        model_aliases(&empty, &[], &mut notes);
        assert_eq!(notes.len(), 1, "{notes:?}");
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
