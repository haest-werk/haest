//! A program that serves a conversation runs a person's slash commands, and
//! never another agent's: `/plan` from an agent is text for the model.

use std::sync::Arc;

use haest_core::fs::MemFs;
use haest_session::{Backend, Hub, Input, start};
use haest_settings::Settings;
use haest_wire::Origin;

use super::{Gateway, hardcoded, session::built};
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
