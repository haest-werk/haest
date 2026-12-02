//! haest's own slash commands, as every host runs them: each one a peer is
//! offered runs here and sends nothing to the model, and `/budget` refuses
//! a cap it cannot keep.

use std::sync::Arc;

use haest_core::fs::MemFs;
use tokio_util::sync::CancellationToken;

use super::keyed;
use crate::{BUILTIN_COMMANDS, Resume, Slash};

/// Every command a peer is offered to complete is one haest runs: none of
/// them goes to the model as text. A name no command has does.
#[tokio::test]
async fn every_offered_command_is_one_haest_runs() {
    let mut rt = keyed(&Arc::new(MemFs::new()), Resume::New).await;
    let cancel = CancellationToken::new();
    for name in BUILTIN_COMMANDS.iter().map(|c| c.name) {
        let outcome = rt.slash(&format!("/{name}"), &cancel).await;
        assert!(
            !matches!(outcome, Slash::Send(_)),
            "/{name} went to the model"
        );
    }
    assert_eq!(rt.slash("/quit", &cancel).await, Slash::Exit);
    let unknown = rt.slash("/no-such-command", &cancel).await;
    assert_eq!(unknown, Slash::Send("/no-such-command".into()));
    assert_eq!(
        rt.slash("plain text", &cancel).await,
        Slash::Send("plain text".into())
    );
}

/// A token cap counts whole tokens: a fraction is refused, never cut to a
/// smaller cap. `0.5` cut to 0 removed the cap the human asked to tighten.
#[tokio::test]
async fn budget_tokens_refuses_a_fraction_and_keeps_the_cap() {
    let mut rt = keyed(&Arc::new(MemFs::new()), Resume::New).await;
    let ledger = rt.agent().deps().shared().ledger().cloned().unwrap();
    let cancel = CancellationToken::new();
    let before = ledger.caps();
    for fraction in ["0.5", "1.5"] {
        let said = rt.ui().warnings().len();
        rt.slash(&format!("/budget tokens {fraction}"), &cancel)
            .await;
        assert_eq!(ledger.caps(), before, "/budget tokens {fraction}");
        assert!(
            rt.ui().warnings().len() > said,
            "/budget tokens {fraction} said no error"
        );
    }

    // A whole number, in the doc's own spelling, is still a cap.
    rt.slash("/budget tokens 4e7", &cancel).await;
    assert_eq!(ledger.caps().max_unpriced_tokens, 40_000_000);
}
