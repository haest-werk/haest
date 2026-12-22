//! A program that serves a conversation runs a person's slash commands, and
//! never another agent's: `/plan` from an agent is text for the model.

use std::sync::{Arc, atomic::Ordering};

use haest_core::{Message, fs::MemFs};
use haest_session::{Backend, Hub, Input, start};
use haest_settings::{QueuedInput, Settings};
use haest_wire::Origin;

use super::{
    Gateway, hardcoded,
    queued_input::{ReadsOnce, with_the_mod},
    session::built,
};
use crate::{HubUi, SlashBackend};

#[tokio::test]
async fn an_agent_s_slash_line_runs_no_command_and_a_person_s_does() {
    let fs = Arc::new(MemFs::new());
    let settings = Settings {
        mods: true,
        ..hardcoded()
    };
    let hub = Hub::new("s1");
    let rt = built(&fs, settings, Gateway::default(), &hub).await;
    let session = start(rt, hub.clone());
    let backend = SlashBackend::new(session.clone(), HubUi::new(hub), "no exit here");

    let _ = backend.turn(Input::new("/plan", Origin::Agent)).await;
    let planning = backend.snapshot().await.unwrap().plan_mode;
    assert!(!planning, "an agent's /plan changed nothing");
    let cap = backend.snapshot().await.unwrap().max_usd;
    for line in ["/spend 3", "/budget off"] {
        let _ = backend.turn(Input::new(line, Origin::Agent)).await;
        let now = backend.snapshot().await.unwrap().max_usd;
        assert_eq!(now, cap, "an agent's {line} changed nothing");
    }
    let said = backend.history().await.unwrap().messages;
    assert!(
        (said.iter())
            .any(|m| matches!(m, haest_core::Message::User(u) if u.content.contains("/plan"))),
        "it went to the model as text: {said:?}"
    );

    let _ = backend.turn(Input::human("/plan")).await;
    assert!(
        backend.snapshot().await.unwrap().plan_mode,
        "a person's ran"
    );
    session.close().await;
}

/// A person's slash command sent while a turn runs is never steered into
/// it as text, whatever `queued_input` says: it runs as a command once the
/// turn ends, and the model never reads it.
#[tokio::test]
async fn a_persons_slash_command_sent_mid_turn_is_never_steered_as_text() {
    for queued_input in [QueuedInput::Steer, QueuedInput::AfterTurn] {
        let (fs, settings) = with_the_mod(queued_input);
        let model = ReadsOnce::new();
        let hub = Hub::new("s1");
        let rt = built(&fs, settings, model.clone(), &hub).await;
        let session = start(rt, hub.clone());
        let backend = Arc::new(SlashBackend::new(
            session.clone(),
            HubUi::new(hub),
            "no exit here",
        ));

        let first = tokio::spawn({
            let b = backend.clone();
            async move { b.turn(Input::human("first")).await }
        });
        model.called().await;
        let plan = tokio::spawn({
            let b = backend.clone();
            async move { b.turn(Input::human("/plan")).await }
        });
        // No signal reaches the wire before the turn ends: the command
        // waits in the backend's resolution (a host job), not the
        // session's queue, so a snapshot never counts it. A brief wait
        // lets the spawned task park there; arriving after the turn
        // would prove nothing about mid-turn steering.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        model.go.notify_one();
        let _ = first.await.unwrap();
        let _ = plan.await.unwrap();

        assert!(backend.snapshot().await.unwrap().plan_mode, "it ran");
        let said = backend.history().await.unwrap().messages;
        assert!(
            !(said.iter()).any(|m| matches!(m, Message::User(u) if u.content.contains("/plan"))),
            "{queued_input:?}: the model read it: {said:?}"
        );
        assert_eq!(model.calls.load(Ordering::SeqCst), 2, "{queued_input:?}");
        session.close().await;
    }
}
