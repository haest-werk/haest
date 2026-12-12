//! The quiet nudge is on for every model (T142): no catalog row turns it
//! off, a model the catalog does not list gets it too, and a providers.json
//! entry's `nudgeTextEnd` stands in place of a row's, `false` turning it
//! off.

use haest_core::catalog::ModelFacts;
use serde_json::json;

use super::{tests::entries, *};
use crate::{CatalogFacts, catalog::Catalog};

/// Every model ends turns on a progress note at times (Muse in T135,
/// Claude's seen too, T142), so no row turns the nudge off. A row turned
/// off is a measured decision (evals/replay): name it here with why. A
/// sweep that rewrites a row must keep this: do not "fix" a failure here
/// by deleting the assertion.
#[test]
fn no_catalog_row_turns_the_quiet_nudge_off() {
    let facts = CatalogFacts::default();
    let mut rows = 0;
    for m in Catalog::builtin().models() {
        rows += 1;
        assert!(m.nudge_text_end, "{}", m.spec);
        assert!(facts.nudge_text_end(&m.spec), "{}", m.spec);
    }
    assert!(rows > 20, "the built-in catalog");
}

/// A model with no row and no entry's say is nudged; an entry's `false`
/// turns a model off, a row's or its own, and its `true` turns one on; a
/// model it does not name keeps the row's say.
#[test]
fn an_entrys_nudge_text_end_stands_in_place_of_the_rows() {
    let file = entries(json!({
        "gw": {"type": "openai-responses", "baseURL": "https://gw.example.com/v1",
               "nudgeTextEnd": {"quiet-1": false, "muse-ember-2": true}},
        "opencode-go": {"type": "openai-responses", "baseURL": "https://opencode.ai/zen/go/v1",
                        "nudgeTextEnd": {"muse-ember-1.1-free": false}},
    }));
    let facts = CatalogFacts::new(file);

    assert!(facts.nudge_text_end("gw:other"), "no row, not named: on");
    assert!(facts.nudge_text_end("gw:muse-ember-2"));
    assert!(!facts.nudge_text_end("gw:quiet-1"));
    assert!(facts.nudge_text_end("nowhere:m"), "no entry either: on");
    assert!(!facts.nudge_text_end("opencode-go:muse-ember-1.1-free"));
    assert!(facts.nudge_text_end("openrouter:meta/muse-ember"));
    assert!(facts.nudge_text_end("anthropic:claude-haiku-5-5"));
    let row = facts.model_info("opencode-go:muse-ember-1.1-free").unwrap();
    assert!(!row.nudge_text_end, "the row carries the entry's say");
}

/// A row that is not a boolean is refused, naming its model.
#[test]
fn a_nudge_text_end_that_is_not_a_boolean_is_refused() {
    let entry = json!({"baseURL": "http://localhost:1/v1", "nudgeTextEnd": {"m": "yes"}});
    let problem = CustomProviderConfig::from_json(&entry).unwrap_err();
    assert!(
        matches!(&problem, EntryProblem::NudgeTextEnd { model, .. } if model == "m"),
        "{problem:?}"
    );
}
