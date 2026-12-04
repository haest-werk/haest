use serde_json::json;

use super::*;

/// `haest ctl inspect` marks the conversation's cost approximate when its
/// snapshot says some of it is haest's estimate of a call, as every other
/// reader of it does, and only then.
#[test]
fn inspect_marks_a_cost_that_holds_an_estimate() {
    let shown = |now: Value| cost(&now).expect("a cost");
    let marked = shown(json!({"usd": 0.0123, "usdEstimated": true}));
    assert!(
        marked.contains('≈') && marked.contains("0.0123"),
        "{marked}"
    );
    let counted = shown(json!({"usd": 0.0123}));
    assert!(
        !counted.contains('≈') && counted.contains("0.0123"),
        "{counted}"
    );
    assert_eq!(cost(&json!({})), None, "no ledger");
}
