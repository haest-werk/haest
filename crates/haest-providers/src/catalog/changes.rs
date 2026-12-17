//! [`CatalogChanges`]: what a downloaded catalog changes against the one in
//! use, for `haest models update` to show before it writes anything.

use std::{collections::BTreeSet, fmt};

use haest_core::catalog::ModelInfo;

use super::Catalog;
use crate::{ModelAliases, aliases::alias_specs};

/// What a new catalog changes against the one in use: the default model
/// when it moves, the rows it adds and drops, the rows whose price, context
/// window, reasoning efforts or input changed (or, failing those, any other
/// fact of the row), and the aliases whose first spec moves (an alias that
/// names a family and a tier follows the newest generation).
///
/// Shown, it is a line each, or one line saying nothing changed: that line
/// is never shown for two catalogs whose models differ in anything.
///
/// # Examples
///
/// ```
/// use haest_core::error::BoxError;
/// use haest_providers::{Catalog, ModelAliases, __private::CatalogChanges};
///
/// # fn main() -> Result<(), BoxError> {
/// let row = |spec: &str| format!(r#"{{"spec": "{spec}", "label": "M", "input": ["text"], "contextWindow": 1000}}"#);
/// let old = Catalog::from_json(&format!(r#"{{"defaultModel": "a:m", "groups": [{{"label": "A", "models": [{}]}}]}}"#, row("a:m")))?;
/// let new = Catalog::from_json(&format!(r#"{{"defaultModel": "a:m", "groups": [{{"label": "A", "models": [{}, {}]}}]}}"#, row("a:m"), row("a:n")))?;
/// let changes = CatalogChanges::between(&old, &new, &ModelAliases::new());
/// assert!(!changes.is_empty());
/// assert!(CatalogChanges::between(&old, &old, &ModelAliases::new()).is_empty());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogChanges {
    /// The default model, before and after, when it moves.
    default_model: Option<(String, String)>,
    added: Vec<String>,
    dropped: Vec<String>,
    /// A row's spec, and what of it changed.
    changed: Vec<(String, Vec<Part>)>,
    /// An alias, the spec it names first in the old catalog and in the new.
    moved: Vec<(String, Option<String>, Option<String>)>,
}

/// What of a row changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Price,
    Window,
    Efforts,
    Input,
    /// None of the above, and yet the row differs (its label, family, tier,
    /// generation, cache facts, a reasoning fact other than its efforts).
    Other,
}

impl Part {
    fn word(self) -> &'static str {
        match self {
            Self::Price => "price",
            Self::Window => "context window",
            Self::Efforts => "efforts",
            Self::Input => "input",
            Self::Other => "other facts",
        }
    }

    /// What of `old` is not as in `new`: empty only when the rows are
    /// equal.
    fn changed(old: &ModelInfo, new: &ModelInfo) -> Vec<Self> {
        let efforts = |r: &ModelInfo| r.reasoning.as_ref().map(|r| r.efforts.clone());
        let named: Vec<Self> = [
            (Self::Price, old.pricing != new.pricing),
            (Self::Window, old.context_window != new.context_window),
            (Self::Efforts, efforts(old) != efforts(new)),
            (Self::Input, old.input != new.input),
        ]
        .into_iter()
        .filter_map(|(part, differs)| differs.then_some(part))
        .collect();
        if named.is_empty() && old != new {
            vec![Self::Other]
        } else {
            named
        }
    }
}

impl CatalogChanges {
    /// What `new` changes against `old`, with `aliases` (the host's, its
    /// provider order included) resolved over each: the spec each names
    /// first, for a conversation on no provider yet.
    pub fn between(old: &Catalog, new: &Catalog, aliases: &ModelAliases) -> Self {
        let specs =
            |c: &Catalog| -> BTreeSet<String> { c.models().map(|m| m.spec.clone()).collect() };
        let (was, now) = (specs(old), specs(new));
        let changed = was
            .intersection(&now)
            .filter_map(|spec| {
                let parts = Part::changed(old.model(spec)?, new.model(spec)?);
                (!parts.is_empty()).then(|| (spec.clone(), parts))
            })
            .collect();
        let known = aliases.snapshot();
        let first = |c: &Catalog, name: &str| {
            alias_specs(c, &known, name, None).and_then(|s| s.into_iter().next())
        };
        let moved = (known.user.keys())
            .map(|name| (name.clone(), first(old, name), first(new, name)))
            .filter(|(_, from, to)| from != to)
            .collect();
        let default_model = (old.default_model() != new.default_model())
            .then(|| (old.default_model.clone(), new.default_model.clone()));
        Self {
            default_model,
            added: now.difference(&was).cloned().collect(),
            dropped: was.difference(&now).cloned().collect(),
            changed,
            moved,
        }
    }

    /// Whether nothing changes.
    pub fn is_empty(&self) -> bool {
        let Self {
            default_model,
            added,
            dropped,
            changed,
            moved,
        } = self;
        default_model.is_none()
            && added.is_empty()
            && dropped.is_empty()
            && changed.is_empty()
            && moved.is_empty()
    }
}

impl fmt::Display for CatalogChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return writeln!(f, "  no model or alias changes");
        }
        if let Some((from, to)) = &self.default_model {
            writeln!(f, "  default model: {from} -> {to}")?;
        }
        for spec in &self.added {
            writeln!(f, "  + {spec}")?;
        }
        for spec in &self.dropped {
            writeln!(f, "  - {spec}")?;
        }
        for (spec, parts) in &self.changed {
            let parts: Vec<&str> = parts.iter().map(|p| p.word()).collect();
            writeln!(f, "  ~ {spec}: {}", parts.join(", "))?;
        }
        let shown = |spec: &Option<String>| spec.clone().unwrap_or_else(|| "(none)".into());
        for (name, from, to) in &self.moved {
            writeln!(f, "  alias {name}: {} -> {}", shown(from), shown(to))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use haest_core::catalog::{ModelGroup, ModelPricing};

    use super::*;
    use crate::ModelSelector;

    fn row(spec: &str, generation: f64) -> ModelInfo {
        let mut row = ModelInfo::new(spec, 1000);
        row.family = Some("v".into());
        row.tier = Some("big".into());
        row.generation = Some(generation);
        row
    }

    fn catalog(rows: Vec<ModelInfo>) -> Catalog {
        let default = rows[0].spec.clone();
        Catalog::new(default, vec![ModelGroup::new("V", rows)])
    }

    /// Added, dropped and changed rows, and an alias that follows the new
    /// generation; an alias of specs, and a row that did not change, do
    /// not show.
    #[test]
    fn the_changes_name_rows_added_dropped_changed_and_aliases_that_move() {
        let old = catalog(vec![row("a:v-1", 1.0), row("a:gone", 0.5)]);
        let mut repriced = row("a:v-1", 1.0);
        repriced.pricing = Some(ModelPricing::new(1.0, 0.1, 2.0));
        repriced.context_window = 2000;
        let new = catalog(vec![repriced, row("a:v-2", 2.0)]);
        let aliases = ModelAliases::new();
        let big = ModelSelector::new("v").with_tier("big");
        aliases.set_selector_alias("big", big).unwrap();
        aliases.set_alias("pinned", ["a:v-1"]).unwrap();
        let changes = CatalogChanges::between(&old, &new, &aliases);
        assert_eq!(changes.added, ["a:v-2"]);
        assert_eq!(changes.dropped, ["a:gone"]);
        assert_eq!(
            changes.changed,
            [("a:v-1".to_string(), vec![Part::Price, Part::Window])]
        );
        let moved = (
            "big".to_string(),
            Some("a:v-1".into()),
            Some("a:v-2".into()),
        );
        assert_eq!(changes.moved, [moved]);
        assert!(CatalogChanges::between(&new, &new, &aliases).is_empty());
    }

    /// A row that differs only in a fact none of the named parts covers, or
    /// a default model that moves, is a change: "no changes" is never said
    /// of two catalogs that differ.
    #[test]
    fn any_other_difference_and_a_new_default_are_changes_too() {
        let old = catalog(vec![row("a:v-1", 1.0), row("a:v-2", 2.0)]);
        let mut relabelled = row("a:v-1", 1.0);
        relabelled.label = "Renamed".into();
        let mut new = catalog(vec![relabelled, row("a:v-2", 2.0)]);
        let none = ModelAliases::new();
        let changes = CatalogChanges::between(&old, &new, &none);
        assert_eq!(changes.changed, [("a:v-1".to_string(), vec![Part::Other])]);
        new = catalog(vec![row("a:v-2", 2.0), row("a:v-1", 1.0)]);
        let changes = CatalogChanges::between(&old, &new, &none);
        let moved = Some(("a:v-1".to_string(), "a:v-2".to_string()));
        assert_eq!(changes.default_model, moved);
        assert!(!changes.is_empty());
    }
}
