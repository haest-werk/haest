//! The quiet nudge is opt-in per model (T171, PLAN D103): the catalog's
//! Muse rows have it, no other row does, a model the catalog does not list
//! gets none, and a providers.json entry's `nudgeTextEnd` stands in place
//! of a row's, or is the only say for a model the catalog does not list.

use haest_core::catalog::ModelFacts;
use serde_json::json;

use super::{tests::entries, *};
use crate::{CatalogFacts, catalog::Catalog};

/// Meta's Muse models end turns on a progress note (T135), so every Muse
/// row opts in, over OpenRouter and OpenCode Go alike; no other row does.
/// On other models the nudge did harm (T171: Claude re-checked finished
/// answers and its meta text replaced them, ergo looped on `Bash true`).
/// A row that opts in is a measured decision (evals/replay). A sweep that
/// rewrites a row must keep this: do not "fix" a failure here by deleting
/// the assertion.
#[test]
fn the_muse_rows_and_only_they_opt_into_the_quiet_nudge() {
    let facts = CatalogFacts::default();
    let mut muse = 0;
    for m in Catalog::builtin().models() {
        let is_muse = m
            .spec
            .split([':', '/'])
            .any(|part| part.starts_with("muse-"));
        muse += usize::from(is_muse);
        assert_eq!(m.nudge_text_end, is_muse, "{}", m.spec);
        assert_eq!(facts.nudge_text_end(&m.spec), is_muse, "{}", m.spec);
    }
    assert!(muse >= 5, "the OpenRouter and OpenCode Go Muse rows");
}

/// T171's models, by name: Claude and ergo get no nudge, nor does a model
/// nothing names.
#[test]
fn claude_ergo_and_an_unknown_model_get_no_quiet_nudge() {
    let facts = CatalogFacts::default();
    for spec in [
        "anthropic:claude-haiku-5-5",
        "anthropic:claude-sonnet-5-5",
        "openrouter:anthropic/claude-opus-5.5",
        "openrouter:amazon/ergo-1.0",
        "nowhere:m",
    ] {
        assert!(!facts.nudge_text_end(spec), "{spec}");
    }
}

/// An entry opts in a model the catalog has no row for, and opts out one
/// it has; a model it does not name keeps the catalog's say.
#[test]
fn an_entrys_nudge_text_end_stands_in_place_of_the_rows() {
    let file = entries(json!({
        "gw": {"type": "openai-responses", "baseURL": "https://gw.example.com/v1",
               "nudgeTextEnd": {"muse-ember-2": true}},
        "opencode-go": {"type": "openai-responses", "baseURL": "https://opencode.ai/zen/go/v1",
                        "nudgeTextEnd": {"muse-ember-1.1-free": false}},
    }));
    let facts = CatalogFacts::new(file);

    assert!(facts.nudge_text_end("gw:muse-ember-2"));
    assert!(!facts.nudge_text_end("gw:other"), "not named, no row: off");
    assert!(!facts.nudge_text_end("opencode-go:muse-ember-1.1-free"));
    assert!(facts.nudge_text_end("openrouter:meta/muse-ember"));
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
