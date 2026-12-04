//! The ledger's USD says when some of it is haest's estimate of a call (its
//! stream cut before the provider counted it), and keeps saying so across a
//! save and a resume.

use super::*;

fn estimated(usage: Usage) -> Usage {
    usage.with_estimated(true)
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

/// What the ledger says of its USD cap, the warning near it and the stop at
/// it, marks the spend approximate when some of it is an estimate, and
/// only then.
#[test]
fn the_cap_texts_mark_an_estimated_spend() {
    // (the warning at 80% of a $1 cap, the stop at it)
    let said = |spend: &dyn Fn(f64) -> Usage| {
        let (l, rec) = ledger_with(1.0, 0);
        l.charge(&spend(0.85));
        let warned = rec.warnings.lock().unwrap().concat();
        l.charge(&spend(0.2));
        (warned, l.exhausted().expect("past the cap"))
    };
    let (warned, stopped) = said(&cost);
    assert!(
        !warned.contains('≈') && !stopped.contains('≈'),
        "{warned} / {stopped}"
    );
    let (warned, stopped) = said(&|usd| estimated(cost(usd)));
    assert!(warned.contains('≈'), "{warned}");
    assert!(stopped.contains('≈'), "{stopped}");
}

/// An estimated call with no price adds its tokens to the unpriced meter:
/// the USD holds none of it, so it is not marked.
#[test]
fn an_estimated_unpriced_call_leaves_the_usd_unmarked() {
    let (l, _) = ledger_with(0.0, 0);
    l.charge(&cost(0.5));
    l.charge(&estimated(Usage::default().with_output(40)));
    let now = l.snapshot();
    assert_eq!((now.unpriced_tokens, now.usd_estimated), (40, false));
}

/// A snapshot written before the mark existed reads as counted, and a
/// counted one is written as it always was: the session file keeps its
/// shape. A marked one carries the mark, and reads back as it was.
#[test]
fn the_session_file_carries_the_mark_only_when_it_is_set() {
    let old: LedgerSnapshot = serde_json::from_value(json!({"usd": 0.5, "unpricedTokens": 0}))
        .expect("a snapshot without the mark");
    assert!(!old.usd_estimated);
    assert_eq!(
        serde_json::to_value(&old).unwrap(),
        json!({"usd": 0.5, "unpricedTokens": 0})
    );

    let marked = LedgerSnapshot {
        usd_estimated: true,
        ..old
    };
    let line = serde_json::to_value(&marked).unwrap();
    assert_eq!(
        line,
        json!({"usd": 0.5, "unpricedTokens": 0, "usdEstimated": true})
    );
    assert_eq!(
        serde_json::from_value::<LedgerSnapshot>(line).unwrap(),
        marked
    );
}
