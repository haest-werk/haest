//! The ledger's USD says when some of it is haest's estimate of a call (its
//! stream cut before the provider counted it), and keeps saying so across a
//! save and a resume.

use super::*;

fn estimated(usage: Usage) -> Usage {
    Usage {
        estimated: true,
        ..usage
    }
}

/// A priced call that is an estimate marks the USD from then on: in the
/// snapshot the hooks save, after a later counted call, and in a ledger
/// that resumes from the snapshot. The line for the human marks it too.
#[test]
fn an_estimated_priced_call_marks_the_usd_for_good() {
    let (l, rec) = ledger_with(0.0, 0);
    l.charge(&cost(0.5));
    assert!(!l.snapshot().usd_estimated, "a counted call");
    assert!(!l.summary().contains('≈'), "{}", l.summary());

    l.charge(&estimated(cost(0.25)));
    l.charge(&cost(0.5));
    let saved = rec.saved.lock().unwrap().last().cloned().unwrap();
    assert!(saved.usd_estimated && saved.usd == 1.25, "{saved:?}");
    assert!(l.summary().contains('≈'), "{}", l.summary());

    let (resumed, _) = ledger_with(0.0, 0);
    resumed.restore(&saved);
    assert_eq!(resumed.snapshot(), saved);
}

/// An estimated call with no price adds its tokens to the unpriced meter:
/// the USD holds none of it, so it is not marked.
#[test]
fn an_estimated_unpriced_call_leaves_the_usd_unmarked() {
    let (l, _) = ledger_with(0.0, 0);
    l.charge(&cost(0.5));
    l.charge(&estimated(Usage {
        output: 40,
        ..Usage::default()
    }));
    let now = l.snapshot();
    assert_eq!((now.unpriced_tokens, now.usd_estimated), (40, false));
}

/// A snapshot written before the mark existed reads as counted, and a
/// counted one is written as it always was: the session file keeps its
/// shape.
#[test]
fn the_mark_is_left_out_of_a_counted_snapshot() {
    let old: LedgerSnapshot = serde_json::from_value(json!({"usd": 0.5, "unpricedTokens": 0}))
        .expect("a snapshot without the mark");
    assert!(!old.usd_estimated);
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        json!({"usd": 0.5, "unpricedTokens": 0})
    );
}
