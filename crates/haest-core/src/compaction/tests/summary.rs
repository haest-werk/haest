//! What a summary call's reply must be before it replaces the head of history:
//! a turn that ended on its own, with text, no tool call, and no cancel.

use super::*;
use crate::provider::{Provider, ProviderRequest, ProviderStream, ResolvedModel};

/// Cancels the run's token while the reply streams (Esc), then answers with what it had.
struct EscMidStream(ScriptedProvider);

impl Provider for EscMidStream {
    fn id(&self) -> &str {
        "esc"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        req.cancel.cancel();
        self.0.stream(req)
    }
}

fn ended(text: &str, stop_reason: StopReason) -> AssistantMessage {
    let mut m = text_answer(text);
    m.stop_reason = stop_reason;
    m
}

/// A stream that died after `text`.
fn died(text: &str) -> AssistantMessage {
    let mut m = ended(text, StopReason::Error);
    m.error_message = Some("stream reset".into());
    m
}

/// The warm reply is `warm`, the cold one `cold`: what compaction made of them.
async fn compact_on(
    warm: AssistantMessage,
    cold: AssistantMessage,
) -> (Result<Option<CompactionResult>, CompactionError>, Agent) {
    let p = ScriptedProvider::new([warm, cold]);
    let mut agent = agent_with(&p);
    let res = compact(&mut agent, &CancellationToken::new(), &CFG).await;
    (res, agent)
}

#[tokio::test]
async fn a_cancelled_summary_is_never_committed() {
    for stop_reason in [StopReason::Aborted, StopReason::EndTurn] {
        let p = ScriptedProvider::new([ended("The user asked", stop_reason), text_answer("COLD")]);
        let mut agent = agent_with(&p);
        let esc = Arc::new(EscMidStream(p.clone()));
        agent.map_deps(|d| d.with_models(ResolvedModel::new(esc, "m")));
        let res = compact(&mut agent, &CancellationToken::new(), &CFG).await;
        assert!(
            matches!(res, Err(CompactionError::Failed { .. })),
            "{stop_reason:?}: {res:?}"
        );
        assert_eq!(agent.history(), history(), "{stop_reason:?}");
        assert_eq!(p.requests().len(), 1, "no second summary after the cancel");
    }
}

#[tokio::test]
async fn a_summary_stream_that_died_mid_way_is_not_a_summary() {
    let (res, _) = compact_on(died("The user wa"), text_answer("COLD")).await;
    let res = res.unwrap().unwrap();
    assert_eq!(
        (res.summary.as_str(), res.path),
        ("COLD", SummaryPath::Cold)
    );

    let (res, agent) = compact_on(died("The user wa"), died("Summ")).await;
    assert!(
        matches!(res, Err(CompactionError::Failed { .. })),
        "{res:?}"
    );
    assert_eq!(agent.history(), history());
}

#[tokio::test]
async fn a_summary_cut_off_at_its_token_limit_is_not_a_summary() {
    let cut = || ended("The user asked for", StopReason::MaxTokens);
    let (res, agent) = compact_on(cut(), cut()).await;
    assert!(
        matches!(res, Err(CompactionError::Failed { .. })),
        "{res:?}"
    );
    assert_eq!(agent.history(), history());
}

#[tokio::test]
async fn a_warm_reply_that_calls_a_tool_is_not_a_summary() {
    let mut warm = tool_answer(&[("x", "Echo", json!({}))]);
    warm.content.insert(
        0,
        AssistantPart::Text {
            text: "Let me check X first.".into(),
        },
    );
    let (res, _) = compact_on(warm.clone(), text_answer("COLD")).await;
    let res = res.unwrap().unwrap();
    assert_eq!(
        (res.summary.as_str(), res.path),
        ("COLD", SummaryPath::Cold)
    );

    let (res, agent) = compact_on(warm.clone(), warm).await;
    assert!(
        matches!(res, Err(CompactionError::Failed { .. })),
        "{res:?}"
    );
    assert_eq!(agent.history(), history());
}

/// Says each call was sent again at a lower output cap, then answers as
/// the scripted provider it wraps.
struct Clamped(ScriptedProvider);

impl Provider for Clamped {
    fn id(&self) -> &str {
        "clamped"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        use futures::StreamExt;
        let clamp = crate::provider::ProviderEvent::MaxTokensClamped {
            from: 4096,
            to: 1234,
        };
        Box::pin(futures::stream::iter([clamp]).chain(self.0.stream(req)))
    }
}

/// Both summary calls, the warm one and the cold one after it, tell the
/// human through the conversation's hooks that they were clamped.
#[tokio::test]
async fn a_clamped_summary_call_warns_warm_and_cold() {
    let p = ScriptedProvider::new([died("The user wa"), text_answer("COLD")]);
    let (mut agent, hooks) = test_support::agent_with(&p, Opts::default());
    agent.replace_history(history());
    let clamped = Arc::new(Clamped(p.clone()));
    agent.map_deps(|d| d.with_models(ResolvedModel::new(clamped, "m")));
    let res = compact(&mut agent, &CancellationToken::new(), &CFG).await;
    assert_eq!(res.unwrap().unwrap().path, SummaryPath::Cold);
    assert_eq!(hooks.warnings.lock().unwrap().len(), 2);
}
