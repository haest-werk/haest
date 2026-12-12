//! haest's own slash commands, as every host runs them: each one a peer is
//! offered runs here and sends nothing to the model, and `/budget` refuses
//! a cap it cannot keep.

use std::sync::Arc;

use haest_core::fs::MemFs;
use tokio_util::sync::CancellationToken;

use super::{hardcoded, keyed};
use crate::{
    BUILTIN_COMMANDS, BuildOptions, Resume, RuntimeInputs, Slash, World, build,
    testkit::{Deny, Recorded},
};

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

/// `/btw` at a prompt: the conversation's model answers from its messages,
/// the person reads the answer, and the conversation keeps none of it. No
/// question, no call.
#[tokio::test]
async fn btw_answers_from_the_conversation_and_keeps_nothing() {
    use haest_core::{
        LoopEvent, Message,
        testing::{ScriptedProvider, text_answer},
    };

    let model = ScriptedProvider::new([text_answer("hi there"), text_answer("You said hi.")]);
    let inputs = RuntimeInputs::new(hardcoded(), World::files(MemFs::new()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let turn = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(turn.error, None, "{turn:?}");
    let cancel = CancellationToken::new();

    let errors = rt.ui().warnings().len();
    assert_eq!(rt.slash("/btw", &cancel).await, Slash::Done);
    assert!(rt.ui().warnings().len() > errors, "/btw alone says how");
    assert_eq!(model.requests().len(), 1, "no call for no question");

    let outcome = rt.slash("/btw what did I say?", &cancel).await;
    assert_eq!(outcome, Slash::Done);
    assert!(rt.ui().infos().contains(&"You said hi.".to_string()));
    let asked = &model.requests()[1];
    assert_eq!(
        asked.tools,
        model.requests()[0].tools,
        "the turn's own tools"
    );
    assert!(matches!(&asked.messages[0], Message::User(u) if u.content.contains("hi")));
    assert_eq!(
        rt.agent().history().len(),
        2,
        "the turn's two messages only"
    );
}
