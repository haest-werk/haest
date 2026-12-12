//! The reply to the quiet nudge: kept in history, shown only when it
//! calls a tool or fails, and never shown in part when the turn stops
//! while it streams.

use super::*;
use crate::{
    provider::{Provider, ProviderRequest, ProviderStream},
    testing::error_answer,
};

/// A reply to the nudge with no tool call ends the turn: it stays in
/// history, and no event shows its text, its thinking or the nudge's
/// notice (T142).
#[tokio::test]
async fn a_text_reply_to_the_nudge_ends_the_turn_kept_but_not_shown() {
    let p = ScriptedProvider::new([
        text_answer("Here is the answer."),
        thought("<!-- empty -->"),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("question", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 2);
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "user", "assistant"]
    );
    assert!(matches!(agent.history().last(),
        Some(Message::Assistant(a)) if a.text() == "<!-- empty -->" && a.hidden));
    assert!(
        matches!(&agent.history()[1], Message::Assistant(a) if !a.hidden),
        "the shown answer is not marked"
    );
    assert_eq!(
        shown(&events),
        ["Here is the answer.", "Here is the answer."],
        "the first reply's delta and answer only"
    );
    assert_eq!(
        guards(&events),
        Vec::<&str>::new(),
        "no notice of the nudge"
    );
}

/// A reply to the nudge that calls a tool goes on as any step, shown
/// whole: the nudge's notice right before it (T142), so the human sees why
/// work started again, then its thinking, its text and its call. The turn's next text reply
/// ends it, with no second nudge.
#[tokio::test]
async fn a_tool_reply_to_the_nudge_goes_on_and_is_shown() {
    let mut acts = thought("Running them.");
    acts.content
        .extend(echo("c1", serde_json::json!({"v": 1})).content);
    let p = ScriptedProvider::new([
        text_answer("Now I'll run the tests."),
        acts,
        text_answer("All green."),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 3);
    assert_eq!(guards(&events), [NUDGE]);
    let shown = shown(&events);
    for text in ["hidden thought", "Running them.", "All green."] {
        assert!(
            shown.iter().any(|s| s == text),
            "{text} not shown: {shown:?}"
        );
    }
    let at = |f: &dyn Fn(&LoopEvent) -> bool| events.iter().position(f).unwrap();
    let notice = at(&|e| matches!(e, LoopEvent::Guard { .. }));
    let text = at(&|e| matches!(e, LoopEvent::TextDelta { text } if text == "Running them."));
    let call = at(&|e| matches!(e, LoopEvent::ToolCallStart { name, .. } if name == "Echo"));
    assert!(
        notice < text && text < call,
        "the held notice, then the held text, before the call they held for"
    );
    let between = &events[notice + 1..call];
    let delta = |e: &LoopEvent| {
        matches!(
            e,
            LoopEvent::TextDelta { .. } | LoopEvent::ThinkingDelta { .. }
        )
    };
    assert!(
        between.iter().all(delta),
        "only the reply's own deltas stand between the notice and its call: {between:?}"
    );
}

/// An empty reply to the nudge is what it asks for: the turn ends, and
/// the empty-reply re-prompt is not sent.
#[tokio::test]
async fn an_empty_reply_to_the_nudge_ends_without_the_re_prompt() {
    let p = ScriptedProvider::new([
        text_answer("Done: the file is written."),
        text_answer(""),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("write it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 2);
    assert_eq!(nudges(agent.history()), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// A reply to the nudge that failed is the human's to see: its error is
/// told, after the nudge's notice that explains the call, and it is not
/// marked hidden.
#[tokio::test]
async fn a_failed_reply_to_the_nudge_is_shown() {
    let p = ScriptedProvider::new([
        text_answer("Now I'll run the tests."),
        error_answer("overloaded"),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end.stop_reason, StopReason::Error);
    let told = events.iter().any(|e| {
        matches!(e, LoopEvent::Assistant { message }
            if message.error_message.as_deref() == Some("overloaded"))
    });
    assert!(told, "the failed reply was not told: {events:?}");
    assert_eq!(guards(&events), [NUDGE]);
    assert!(matches!(agent.history().last(),
        Some(Message::Assistant(a)) if !a.hidden));
}

/// The test model's second call: streams text, then the person stops the
/// turn mid-stream (Esc), and it ends Aborted with what it had.
struct StoppedOnSecond(ScriptedProvider, std::sync::atomic::AtomicUsize);

impl Provider for StoppedOnSecond {
    fn id(&self) -> &str {
        "stopped"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            req.cancel.cancel();
        }
        self.0.stream(req)
    }
}

/// A turn stopped while the reply to the nudge streams shows none of it:
/// its held text is dropped with the reply.
#[tokio::test]
async fn a_reply_to_the_nudge_stopped_mid_stream_shows_nothing() {
    let mut cut = text_answer("Running th");
    cut.stop_reason = StopReason::Aborted;
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), cut]);
    let mut agent = nudged(&p);
    let stopping = Arc::new(StoppedOnSecond(p.clone(), Default::default()));
    agent.map_deps(|d| d.with_models(crate::provider::ResolvedModel::new(stopping, "m1")));
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(p.requests().len(), 2);
    assert_eq!(
        shown(&events),
        ["Now I'll run the tests.", "Now I'll run the tests."],
        "the first reply's delta and answer only"
    );
}

/// Input steered in while the reply to the nudge streams lands after it:
/// the hidden reply stays hidden, and the answer to the steering is shown
/// and ends the turn with no second nudge.
#[tokio::test]
async fn steering_after_a_hidden_reply_is_answered_and_shown() {
    let p = ScriptedProvider::new([
        text_answer("first"),
        text_answer("<!-- empty -->"),
        text_answer("steered answer"),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let control = agent.control();
    let mut events = Vec::new();
    // Steered as the second call (the reply to the nudge) starts.
    let mut calls = 0;
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::ModelStart { .. }) {
            calls += 1;
            if calls == 2 {
                control.steer("one more thing");
            }
        }
        events.push(ev);
    };
    let end = agent.run("question", &mut sink).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    let requests = p.requests();
    assert_eq!(requests.len(), 3);
    assert!(matches!(requests[2].messages.last(),
        Some(Message::User(u)) if u.content == "one more thing" && u.nudge.is_none()));
    assert_eq!(guards(&events), Vec::<&str>::new());
    let shown = shown(&events);
    assert!(shown.iter().any(|s| s == "steered answer"), "{shown:?}");
    assert!(!shown.iter().any(|s| s.contains("empty")), "{shown:?}");
}

/// A reply to the nudge stopped after its call started streaming was
/// shown, the nudge's notice with it: it is not marked hidden, so a history
/// drawn again shows what went by (T142 review F29).
#[tokio::test]
async fn a_reply_to_the_nudge_stopped_after_its_call_started_is_not_hidden() {
    let mut cut = thought("Running them.");
    cut.content
        .extend(echo("c1", serde_json::json!({"v": 1})).content);
    cut.stop_reason = StopReason::Aborted;
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), cut]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(guards(&events), [NUDGE], "the notice went by");
    assert!(shown(&events).iter().any(|s| s == "Running them."));
    let reply = agent.history().iter().rev().find_map(|m| match m {
        Message::Assistant(a) => Some(a),
        _ => None,
    });
    assert!(reply.is_some_and(|a| !a.hidden), "{:?}", agent.history());
}
