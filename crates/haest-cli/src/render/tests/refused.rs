//! A request too big to send, as the human reads it: haest-core's refusal,
//! the `haest` command's remedy after it, drawn by the renderer.

use haest::{
    config::Source,
    core::{
        Agent, AgentDeps, AgentOptions, Provider, ProviderRequest, ProviderStream, ResolvedModel,
        SharedDeps, ShutWorkspace, Tools, TurnCaps, answer_stream, remedy::Limit,
    },
};

use super::*;

/// A provider the request never reaches: it is refused before it is sent.
struct Unreached;

impl Provider for Unreached {
    fn id(&self) -> &str {
        "unreached"
    }

    fn stream(&self, _: ProviderRequest) -> ProviderStream {
        answer_stream(|_| async { AssistantMessage::start("unreached", "m") })
    }
}

/// The events of one turn whose request is over `max_request_tokens`, with
/// the `haest` command's own remedies.
async fn refused_turn() -> Vec<LoopEvent> {
    let shared = SharedDeps::new(
        |_: &str| Ok(ResolvedModel::new(Unreached, "m")),
        "/",
        ShutWorkspace,
    )
    .with_turn_caps(TurnCaps {
        max_request_tokens: 10,
        ..TurnCaps::default()
    })
    .with_remedies(|limit: Limit| crate::remedy::remedy(limit, true, &Source::Default));
    let mut agent = Agent::new(
        AgentDeps::new(shared, Tools::new(), ""),
        AgentOptions::new("unreached:m"),
    );
    let mut events = Vec::new();
    let _ = agent
        .run("a request well over ten tokens long", &mut events)
        .await;
    events
}

/// The refusal reads once: one word says the call failed, and the way past
/// it (the remedy, which names /compact) is said once, not once by
/// haest-core and again by the host.
#[tokio::test]
async fn a_request_too_big_reads_once() {
    let (_, err) = render(false, &refused_turn().await);
    let said = |word: &str| err.to_lowercase().matches(word).count();
    assert_eq!(said("failed") + said("refused"), 1, "{err}");
    assert_eq!(said("compact"), 1, "{err}");
}
