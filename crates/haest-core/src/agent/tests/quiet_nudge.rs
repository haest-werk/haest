//! The quiet nudge (T135): a model the facts opt in
//! ([`ModelFacts::nudge_text_end`]) gets one nudge when a text reply would
//! end its turn at a real end, and the reply to it is kept in history but
//! shown only when it calls a tool.
//!
//! [`ModelFacts::nudge_text_end`]: crate::catalog::ModelFacts::nudge_text_end

use super::*;
use crate::{
    agent::turn::{EMPTY_REPROMPT, QUIET_NUDGE as NUDGE},
    messages::{AssistantMessage, AssistantPart, Nudge},
};

/// A host whose conversation can still be woken.
struct Wakes;

#[async_trait::async_trait]
impl AgentHooks for Wakes {
    fn can_wake(&self) -> bool {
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

/// How many quiet nudges `history` holds: what the model was sent, shown
/// or not.
fn nudges(history: &[Message]) -> usize {
    let quiet = |m: &&Message| matches!(m, Message::User(u) if u.nudge == Some(Nudge::Quiet));
    history.iter().filter(quiet).count()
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
/// loop marks as its own ([`Nudge::Quiet`]); the reply to it ends the turn,
/// and the human, shown neither, sees no notice of it (T142).
#[tokio::test]
async fn an_opted_in_text_reply_gets_exactly_one_nudge() {
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), text_answer("")]);
    let mut agent = nudged(&p);
    let mut events = Vec::new();
    let end = agent.run("fix it", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(nudges(agent.history()), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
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

/// A model the facts do not opt in ends on its text reply, as before.
#[tokio::test]
async fn a_model_not_opted_in_is_not_nudged() {
    let p = ScriptedProvider::new([text_answer("Now I'll run the tests."), text_answer("x")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let mut events = Vec::new();
    let _ = agent.run("fix it", &mut events).await;

    assert_eq!(p.requests().len(), 1);
    assert_eq!(nudges(agent.history()), 0);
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
        assert_eq!(nudges(agent.history()), 0, "{case}");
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
    assert_eq!(nudges(agent.history()), 0);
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
    assert_eq!(nudges(agent.history()), 0);
}

/// A subagent's text reply ends its run and is its answer to its parent,
/// with nobody there to tell it to go on: it is nudged as main is (T142),
/// its hooks saying whether anything can wake its run.
#[tokio::test]
async fn a_subagent_is_nudged_too() {
    let p = ScriptedProvider::new([text_answer("Running the gates."), text_answer("")]);
    let mut agent = nudged(&p);
    agent.map_deps(|d| d.with_subagent("helper-1"));
    let mut events = Vec::new();
    let _ = agent.run("look", &mut events).await;

    assert_eq!(p.requests().len(), 2);
    assert_eq!(nudges(agent.history()), 1);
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
    for turn in 1..=2 {
        let _ = agent.run("question", &mut Vec::new()).await;
        assert_eq!(nudges(agent.history()), turn);
    }
    assert_eq!(p.requests().len(), 4);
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
    // The re-prompt's notice is told as it is sent; the nudge's is held
    // with its hidden reply.
    assert_eq!(guards(&events), [EMPTY_REPROMPT]);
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

/// A test that scripts no reply to the nudge fails saying so: the
/// scripted provider names the nudge when its script runs out on one
/// (T142 review F31).
#[tokio::test]
async fn a_script_out_on_the_nudge_says_so() {
    let p = ScriptedProvider::new([text_answer("Here it is.")]);
    let mut agent = nudged(&p);
    let end = agent.run("question", &mut Vec::new()).await;

    let error = end.error.unwrap_or_default();
    assert!(error.contains("out of script"), "{error}");
    assert!(error.contains("quiet nudge"), "{error}");
}

mod interactive;
mod reply;
