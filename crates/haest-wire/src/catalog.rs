//! [`CatalogInfo`]: the model catalog a conversation runs on, as the
//! `inventory` reply carries it ([`Inventory::catalog`](crate::Inventory::catalog)).

use serde::{Deserialize, Serialize};

use crate::words::{lenient, word_enum};

word_enum! {
    /// Where the catalog came from ([`CatalogInfo::source`]). More may
    /// come: a `match` has a `_` arm. In a reply, a word this haest does
    /// not know reads as `bundled`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum CatalogSource ("catalog source", unknown = Bundled) {
        /// The catalog haest was built with.
        Bundled = "bundled",
        /// A newer one `haest models update` downloaded.
        Downloaded = "downloaded",
    }
}

/// The model catalog a conversation runs on: its revision, where it came
/// from, and its groups of models.
///
/// ```
/// use haest_wire::{CatalogInfo, CatalogSource};
/// use serde_json::json;
///
/// let groups = vec![json!({"label": "Local", "models": []})];
/// let catalog = CatalogInfo::new(7, CatalogSource::Downloaded, groups);
/// let sent = serde_json::to_value(&catalog).unwrap();
/// assert_eq!(sent, json!({"revision": 7, "source": "downloaded", "groups": [{"label": "Local", "models": []}]}));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CatalogInfo {
    /// The catalog's `revision`: it grows with every change to it.
    pub revision: u64,
    /// Whether it is the catalog haest was built with or a newer download.
    #[serde(deserialize_with = "lenient")]
    pub source: CatalogSource,
    /// Its groups of models, in the order a picker shows them, each as the
    /// catalog's `models.json` writes a group: `{"label": "...", "models":
    /// [{"spec": "...", "label": "...", "input": [...], "contextWindow":
    /// ..., ...}]}` (haest-core's `ModelGroup`). Kept as JSON here: a peer
    /// reads the rows it knows, and a row haest adds a key to stays whole.
    pub groups: Vec<serde_json::Value>,
}

impl CatalogInfo {
    /// The catalog of `revision`, from `source`, with these `groups`.
    pub fn new(revision: u64, source: CatalogSource, groups: Vec<serde_json::Value>) -> Self {
        Self {
            revision,
            source,
            groups,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{CatalogInfo, CatalogSource};
    use crate::Inventory;

    #[test]
    fn an_inventory_without_a_catalog_sends_no_key_and_an_older_reply_reads_as_none() {
        let sent = serde_json::to_value(Inventory::new("1.0")).unwrap();
        assert!(sent.get("catalog").is_none(), "{sent}");
        let read: Inventory = serde_json::from_value(sent).unwrap();
        assert_eq!(read.catalog, None);
    }

    #[test]
    fn a_source_this_haest_does_not_know_reads_as_bundled() {
        let read: CatalogInfo =
            serde_json::from_value(json!({"revision": 3, "source": "mirrored", "groups": []}))
                .unwrap();
        assert_eq!(read, CatalogInfo::new(3, CatalogSource::Bundled, vec![]));
    }
}
