//! Temporary caps: in force until their moment, never saved, and the
//! warning heard again once they end.

use super::*;
use crate::{caps::ConversationCapOverrides, testing::FakeWallClock};

const START: u64 = 1_800_000_000_000;
const END: u64 = START + 60_000;

fn usd(cap: f64) -> ConversationCapOverrides {
    ConversationCapOverrides {
        max_usd: Some(cap),
        ..Default::default()
    }
}

/// A $10 ledger with `spent` on it, lifted to $20 until [`END`].
fn lifted(spent: f64) -> (Ledger, Arc<Recorder>, FakeWallClock) {
    let wall = FakeWallClock::install(START);
    let (ledger, rec) = ledger_with(10.0, 1000);
    ledger.charge(&cost(spent));
    ledger.set_temporary_caps(usd(20.0), END);
    (ledger, rec, wall)
}

fn warnings(rec: &Recorder) -> usize {
    rec.warnings.lock().unwrap().len()
}

#[test]
fn a_lift_ends_at_its_exact_moment() {
    let (ledger, _, wall) = lifted(12.0);
    wall.set(END - 1);
    assert_eq!(ledger.exhausted(), None);
    assert_eq!(ledger.available(), Some(8.0));
    assert_eq!(ledger.caps().max_unpriced_tokens, 1000);
    let lift = ledger.temporary_caps().unwrap();
    assert_eq!((lift.caps, lift.until_ms), (usd(20.0), END));

    wall.set(END);
    assert!(ledger.exhausted().is_some());
    assert_eq!(ledger.available(), Some(0.0));
    assert_eq!(ledger.caps().max_usd, 10.0);
    assert_eq!(ledger.temporary_caps(), None);
}

#[test]
fn a_clock_set_back_ends_a_lift() {
    let (ledger, _, wall) = lifted(12.0);
    wall.set(START - 1);
    assert_eq!(ledger.temporary_caps(), None);
    wall.set(START);
    assert_eq!(ledger.caps().max_usd, 10.0, "ended for good");
}

#[test]
fn a_zero_lifts_the_cap_altogether() {
    let (ledger, _, wall) = lifted(12.0);
    ledger.set_temporary_caps(usd(0.0), END);
    ledger.charge(&cost(100.0));
    assert_eq!(ledger.exhausted(), None);
    wall.set(END);
    assert!(ledger.exhausted().is_some());
}

#[test]
fn an_empty_override_ends_a_lift_early() {
    let (ledger, _, _wall) = lifted(12.0);
    assert_eq!(ledger.exhausted(), None);
    ledger.set_temporary_caps(ConversationCapOverrides::default(), END);
    assert_eq!(ledger.temporary_caps(), None);
    assert_eq!(ledger.caps().max_usd, 10.0);
    assert!(ledger.exhausted().is_some());
}

#[test]
fn a_snapshot_taken_during_a_lift_restores_with_the_old_caps() {
    let (ledger, rec, _wall) = lifted(1.0);
    ledger.charge(&cost(11.0));
    assert_eq!(ledger.exhausted(), None);
    let saved = rec.saved.lock().unwrap().last().unwrap().clone();
    assert_eq!(saved, ledger.snapshot());

    let (resumed, _) = ledger_with(10.0, 1000);
    resumed.restore(&saved);
    assert_eq!(resumed.caps().max_usd, 10.0);
    assert!(resumed.exhausted().is_some());

    // Into a ledger that has a lift of its own: that lift is gone too.
    ledger.restore(&saved);
    assert_eq!(ledger.temporary_caps(), None);
    assert!(ledger.exhausted().is_some());
}

#[test]
fn a_permanent_cap_set_during_a_lift_applies_at_once_and_leaves_the_other_lifted() {
    let (ledger, _, wall) = lifted(12.0);
    let both = ConversationCapOverrides {
        max_unpriced_tokens: Some(5000),
        ..usd(20.0)
    };
    ledger.set_temporary_caps(both, END);
    ledger.set_cap(ConversationCap::Usd(15.0));
    assert_eq!(ledger.caps().max_usd, 15.0);
    assert_eq!(ledger.caps().max_unpriced_tokens, 5000);

    ledger.set_cap(ConversationCap::UnpricedTokens(2000));
    assert_eq!(ledger.temporary_caps(), None, "nothing left of the lift");
    wall.set(END);
    assert_eq!(ledger.caps().max_usd, 15.0);
    assert_eq!(ledger.caps().max_unpriced_tokens, 2000);
}

/// Whatever was heard before or during the lift: the cap back in force is
/// near again, and that is news.
#[test]
fn the_warning_is_heard_again_after_a_lift_ends() {
    for during in [0.1, 8.0] {
        let (ledger, rec, wall) = lifted(8.5);
        ledger.charge(&cost(during));
        let before = warnings(&rec);
        wall.set(END);
        ledger.charge(&cost(0.1));
        assert_eq!(warnings(&rec), before + 1, "{during} spent during it");
        ledger.charge(&cost(0.1));
        assert_eq!(warnings(&rec), before + 1, "once");
    }
}

/// Even when something only read the ledger in between.
#[test]
fn the_warning_is_heard_after_a_tighter_cap_ends() {
    let (ledger, rec, wall) = lifted(1.0);
    ledger.set_temporary_caps(usd(5.0), END);
    ledger.charge(&cost(3.5));
    assert_eq!(warnings(&rec), 1);
    wall.set(END);
    assert_eq!(ledger.exhausted(), None);
    ledger.charge(&cost(4.0));
    assert_eq!(warnings(&rec), 2);
}

#[test]
fn ending_no_lift_changes_nothing() {
    let _wall = FakeWallClock::install(START);
    let (ledger, rec) = ledger_with(10.0, 0);
    ledger.charge(&cost(8.5));
    ledger.set_temporary_caps(ConversationCapOverrides::default(), END);
    ledger.charge(&cost(0.1));
    assert_eq!(warnings(&rec), 1);
}
