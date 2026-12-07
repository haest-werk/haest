//! The ledger's texts count unpriced tokens in words that agree with the
//! count: one token.

use super::*;

/// A cap of one unpriced token, reached by a call that billed one: the
/// stop and the summary each say "1 token", not "1 tokens".
#[test]
fn one_unpriced_token_reads_in_the_singular() {
    let (ledger, _) = ledger_with(0.0, 1);
    ledger.charge(&Usage {
        input: 1,
        ..Usage::default()
    });
    let stop = ledger.exhausted().expect("at the cap");
    assert!(stop.contains("billed 1 token on"), "{stop}");
    let summary = ledger.summary();
    assert!(summary.contains("1 unpriced token billed"), "{summary}");
}
