//! The quiet nudge (T135): a model the facts opt in
//! ([`ModelFacts::nudge_text_end`]) gets one nudge when a text reply would
//! end its turn at a real end, and the reply to it is kept in history but
//! shown only when it calls a tool.
//!
//! [`ModelFacts::nudge_text_end`]: crate::catalog::ModelFacts::nudge_text_end

use std::time::Instant;

use super::*;
use crate::{
    agent::turn::{EMPTY_REPROMPT, QUIET_NUDGE as NUDGE},
    messages::{AssistantMessage, AssistantPart, Nudge},
    provider::{Provider, ProviderRequest, ProviderStream},
    testing::error_answer,
};

/// A host whose conversation can still be woken.
struct Wakes;

#[async_trait::async_trait]
impl AgentHooks for Wakes {
    fn can_wake(&self, _turn_started: Instant) -> bool {
        true
    }
}

/// The test agent on `p`, its model opted in.
fn nudged(p: &ScriptedProvider) -> Agent {
    let (mut agent, _) = agent_with(p, Opts::default());
    agent.map_deps(|d| d.with_facts(Nudges));
    agent
}

/// Every text the human was shown: streamed deltas and whole answers.
fn shown(events: &[LoopEvent]) -> Vec<String> {
    let texts = events.iter().filter_map(|e| match e {
        LoopEvent::TextDelta { text } | LoopEvent::ThinkingDelta { text } => Some(text.clone()),
        LoopEvent::Assistant { message } => Some(message.text()),
        _ => None,
    });
    texts.filter(|t| !t.is_empty()).collect()
}

/// A reply with thinking and `text`, no tool call.
fn thought(text: &str) -> AssistantMessage {
    let mut answer = text_answer(text);
    answer.content.insert(
        0,
        AssistantPart::Thinking {
            thinking: "hidden thought".into(),
            signature: Some("sig".into()),
            redacted: None,
        },
    );
    answer
}

/// A text reply at a real end gets the nudge once, as a user message the
/// loop marks as its own ([`Nudge::Quiet`]) and the human sees as a
/// notice; the reply to it ends the turn.
#[tokio::test]
async fn an_opted_in_text_reply_gets_exactly_one_nudge() {
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), text_answer("")]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(guards(&events), [NUDGE]);
    let requests = p.requests();
    assert_eq!(requests.len(), 2);
    assert!(matches!(requests[1].messages.last(),
        Some(Message::User(u)) if u.content == NUDGE && u.nudge == Some(Nudge::Quiet)));
}

/// The nudge's words are what was measured on Muse Ember (T135: 6 of 6
/// took the step they had only described, done answers ended): a change
/// to them is a new measurement, not an edit.
#[test]
fn the_nudge_says_what_was_measured() {
    assert_eq!(
        NUDGE,
        "Your last message made no tool call, so the turn ends here unless you act. \
         If you described a step you have not taken, take it now with a tool call. \
         If you asked the user something, are waiting on them, or are finished, reply \
         with an empty message: they already have your last message."
    );
}

/// A reply to the nudge with no tool call ends the turn: it stays in
/// history, and no event shows its text or its thinking.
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
}

/// A reply to the nudge that calls a tool goes on as any step, shown
/// whole: its text, its thinking and its call. The turn's next text reply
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
    let text = at(&|e| matches!(e, LoopEvent::TextDelta { text } if text == "Running them."));
    let call = at(&|e| matches!(e, LoopEvent::ToolCallStart { name, .. } if name == "Echo"));
    assert!(
        text < call,
        "the held text is told before the call it held for"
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
    assert_eq!(guards(&events), [NUDGE]);
}

/// A model the facts do not opt in ends on its text reply, as before.
#[tokio::test]
async fn a_model_not_opted_in_is_not_nudged() {
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), text_answer("x")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let mut events = Vec::new();
    let _ = agent.run("fix it", &mut events).await;

    assert_eq!(p.requests().len(), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// A reply cut at its token limit, a refusal, and a reply from a turn the
/// person stopped are no real end: no nudge.
#[tokio::test]
async fn a_cut_refused_or_stopped_reply_is_not_nudged() {
    let mut cut = text_answer("Now I'll");
    cut.stop_reason = StopReason::MaxTokens;
    let mut refused = text_answer("I can't help with that.");
    refused.stop_reason = StopReason::Refusal;
    for (case, first, stop) in [("cut", cut, false), ("refused", refused, false)]
        .into_iter()
        .chain([("stopped", text_answer("Now I'll run them."), true)])
    {
        let p = ScriptedProvider::new([first, text_answer("unused")]);
        let mut agent = nudged(&p);
        let control = agent.control();
        let mut events = Vec::new();
        let mut sink = |ev: LoopEvent| {
            if stop && matches!(ev, LoopEvent::Assistant { .. }) {
                control.abort();
            }
            events.push(ev);
        };
        let _ = agent.run("fix it", &mut sink).await;
        assert_eq!(p.requests().len(), 1, "{case}");
        assert_eq!(guards(&events), Vec::<&str>::new(), "{case}");
    }
}

/// While something the conversation started can still wake it (the
/// host's [`AgentHooks::can_wake`]), a text reply ends the turn: no nudge.
#[tokio::test]
async fn no_nudge_while_the_host_can_be_woken() {
    let p = ScriptedProvider::new([text_answer("Waiting on the build."), text_answer("x")]);
    let mut agent = nudged(&p);
    agent.map_deps(|d| d.with_hooks(Wakes));
    let mut events = Vec::new();
    let _ = agent.run("build it", &mut events).await;

    assert_eq!(p.requests().len(), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
}

/// Input steered in before the reply ends the turn lands instead of the
/// nudge; the reply that answers it is the real end, and gets the nudge.
#[tokio::test]
async fn steering_lands_before_the_nudge() {
    let p = ScriptedProvider::new([
        text_answer("first"),
        text_answer("steered answer"),
        text_answer(""),
    ]);
    let mut agent = nudged(&p);
    let control = agent.control();
    let mut steered = false;
    let mut events = Vec::new();
    let mut sink = |ev: LoopEvent| {
        if !steered && matches!(ev, LoopEvent::Assistant { .. }) {
            steered = true;
            control.steer("one more thing");
        }
        events.push(ev);
    };
    let _ = agent.run("question", &mut sink).await;

    let requests = p.requests();
    assert_eq!(requests.len(), 3);
    assert!(matches!(requests[1].messages.last(),
        Some(Message::User(u)) if u.content == "one more thing"));
    assert!(matches!(requests[2].messages.last(),
        Some(Message::User(u)) if u.content == NUDGE));
}

/// A turn that winds down concludes as it is: no nudge.
#[tokio::test]
async fn no_nudge_while_winding_down() {
    use crate::{threshold::Thresholds, wind_down::WindDown};

    let p = ScriptedProvider::new([
        echo("c1", serde_json::json!({"v": 1})),
        text_answer("Concluding."),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    agent.map_deps(|d| {
        d.with_turn_caps(|_: &str| Some(turn_caps(|c| c.max_turn_tokens = 20)))
            .with_thresholds(Thresholds::default().wind_down(WindDown::at(0.5).unwrap()))
    });
    let mut events = Vec::new();
    let end = agent.run("go", &mut events).await;

    assert!(end.wound_down.is_some());
    assert_eq!(p.requests().len(), 2);
    assert!(!guards(&events).contains(&NUDGE));
}

/// A subagent's text reply goes back to its parent as its answer: no
/// nudge (the conversation's main agent only).
#[tokio::test]
async fn a_subagent_is_not_nudged() {
    let p = ScriptedProvider::new([text_answer("The answer."), text_answer("x")]);
    let mut agent = nudged(&p);
    agent.map_deps(|d| d.with_subagent("helper-1"));
    let mut events = Vec::new();
    let _ = agent.run("look", &mut events).await;

    assert_eq!(p.requests().len(), 1);
}

/// One nudge a turn: each turn gets its own.
#[tokio::test]
async fn each_turn_gets_its_own_nudge() {
    let p = ScriptedProvider::new([
        text_answer("one"),
        text_answer(""),
        text_answer("two"),
        text_answer(""),
    ]);
    let mut agent = nudged(&p);
    for _ in 0..2 {
        let mut events = Vec::new();
        let _ = agent.run("question", &mut events).await;
        assert_eq!(guards(&events), [NUDGE]);
    }
    assert_eq!(p.requests().len(), 4);
}

/// A reply to the nudge that failed is the human's to see: its error is
/// told, and it is not marked hidden.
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
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Guard { .. }) {
            control.steer("one more thing");
        }
        events.push(ev);
    };
    let end = agent.run("question", &mut sink).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    let requests = p.requests();
    assert_eq!(requests.len(), 3);
    assert!(matches!(requests[2].messages.last(),
        Some(Message::User(u)) if u.content == "one more thing" && u.nudge.is_none()));
    assert_eq!(guards(&events), [NUDGE]);
    let shown = shown(&events);
    assert!(shown.iter().any(|s| s == "steered answer"), "{shown:?}");
    assert!(!shown.iter().any(|s| s.contains("empty")), "{shown:?}");
}

/// An empty reply gets the re-prompt, and the visible reply to that is the
/// real end that gets the nudge: both in one turn, each once.
#[tokio::test]
async fn a_re_prompt_and_the_nudge_in_one_turn() {
    let p = ScriptedProvider::new([
        text_answer(""),
        text_answer("Now I'll run the tests."),
        text_answer(""),
        text_answer("unused"),
    ]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(guards(&events), [EMPTY_REPROMPT, NUDGE]);
    assert_eq!(p.requests().len(), 3);
    let marks: Vec<_> = (agent.history().iter())
        .filter_map(|m| match m {
            Message::User(u) => Some(u.nudge),
            _ => None,
        })
        .collect();
    assert_eq!(
        marks,
        [None, Some(Nudge::EmptyReprompt), Some(Nudge::Quiet)]
    );
}
