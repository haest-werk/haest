//! Input steered into a turn under the explicit-end policy (T68): what
//! arrives before the end joins the turn, what arrives after waits.

use std::sync::OnceLock;

use super::*;
use crate::AgentControl;

/// Steering that arrives once the end's result landed is too late for this
/// turn: it waits for the next one.
#[tokio::test]
async fn a_sole_end_turn_ends_and_late_input_waits_for_the_next_turn() {
    let p = ScriptedProvider::new([end_call("end", EndTurnStatus::NeedsInput)]);
    let mut agent = with_policy(&p, true);
    let control = agent.control();
    let mut events = Vec::new();
    let end = agent
        .run("go", &mut |ev| {
            if matches!(ev, LoopEvent::ToolResult { .. }) {
                control.steer("next turn");
            }
            events.push(ev);
        })
        .await;

    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(end.end_status, Some(EndTurnStatus::NeedsInput));
    assert_eq!(
        events.last().and_then(LoopEvent::to_turn_outcome),
        Some(end)
    );
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    let landed = results(&events);
    assert_eq!(landed.len(), 1);
    assert_eq!(landed[0].tool_call_id, "end");
    assert!(!landed[0].is_error);
    assert_eq!(control.take_queued().as_deref(), Some("next turn"));
}

/// T68: a line steered while the model streams a text-only answer joins the
/// turn at the next step, as under the implicit end. It takes the place of
/// the protocol nudge and does not use up one of its retries.
#[tokio::test]
async fn input_steered_during_a_text_only_answer_joins_the_turn_instead_of_the_nudge() {
    let p = ScriptedProvider::new([
        text_answer("working on it"),
        end_call("end", EndTurnStatus::Complete),
    ]);
    let mut agent = with_policy(&p, true);
    let control = agent.control();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer("also say banana");
            }
        })
        .await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    assert!(!end.ended_without_end_turn);
    let sent = &p.requests()[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "also say banana"));
    assert_eq!(control.take_queued(), None);
}

/// T68: a line steered while the model streams the answer that ends the turn
/// (a sole EndTurn) is read in the same turn: the call's result lands, the
/// text lands after it, the model answers again. The hook is not asked about
/// an end that did not happen.
#[tokio::test]
async fn input_steered_during_the_explicit_end_step_continues_the_turn() {
    let p = ScriptedProvider::new([
        end_call("first", EndTurnStatus::Complete),
        end_call("last", EndTurnStatus::Complete),
    ]);
    let host = Arc::new(Asking::default());
    let mut agent = with_policy(&p, true);
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let control = agent.control();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer("one more thing");
            }
        })
        .await;

    assert_eq!(end.end_status, Some(EndTurnStatus::Complete));
    let requests = p.requests();
    assert_eq!(requests.len(), 2);
    let sent = &requests[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "tool", "user"]);
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == "one more thing"));
    let asked = host.seen.lock().unwrap();
    let ends = asked
        .iter()
        .filter(|a| matches!(a, Asked::TurnEnd { .. }))
        .count();
    assert_eq!(ends, 1, "only the real end asks the hook");
}

/// T68 review B1: the person stops the turn while its sole EndTurn runs,
/// steering queued. The turn ends aborted and the steering stays queued for
/// the caller (the session gives it back); it never lands unanswered.
#[tokio::test]
async fn a_stop_during_the_end_leaves_steering_queued_and_lands_no_user_message() {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let stops = control.clone();
    let end_tool = FnTool::arc(END_TURN, true, move |_, _| {
        let control = stops.get().expect("set before the turn ran").clone();
        async move {
            control.steer("one more thing");
            control.abort();
            Ok(ToolOutput::text("complete"))
        }
    });
    let p = ScriptedProvider::new([
        end_call("end", EndTurnStatus::Complete),
        text_answer("never asked"),
    ]);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            explicit_end_turn: true,
            tools: Some(vec![end_tool]),
            ..Default::default()
        },
    );
    control.set(agent.control()).unwrap();

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    assert_eq!(
        agent.control().take_queued().as_deref(),
        Some("one more thing")
    );
}

/// T68 review B4: steering read in place of the nudge spends no retry, so
/// both nudges still follow it before a text-only answer ends the turn.
#[tokio::test]
async fn steering_read_in_place_of_the_nudge_spends_no_retry() {
    let p = ScriptedProvider::new(["one", "two", "three", "four"].map(text_answer));
    let mut agent = with_policy(&p, true);
    let control = agent.control();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer("also this");
            }
        })
        .await;

    assert!(end.ended_without_end_turn);
    let requests = p.requests();
    assert_eq!(requests.len(), 4);
    let sent = &requests[3].messages;
    assert_eq!(
        roles(sent),
        [
            "user",
            "assistant",
            "user",
            "assistant",
            "user",
            "assistant",
            "user"
        ]
    );
    assert!(matches!(&sent[2], Message::User(u) if u.content == "also this"));
    assert!(
        matches!((&sent[4], &sent[6]), (Message::User(a), Message::User(b))
        if a.content == b.content && a.content.contains(END_TURN))
    );
}

/// A host that stops the turn while the media of the steered `STEER` loads
/// (a link it fetches), then returns normally.
#[derive(Default)]
struct StopsWhileLoading {
    control: OnceLock<AgentControl>,
}

const STEER: &str = "see https://example.com";

#[async_trait]
impl AgentHooks for StopsWhileLoading {
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<crate::messages::MediaPart>, Vec<String>) {
        if text == STEER {
            self.control.get().expect("set before the turn ran").abort();
        }
        (Vec::new(), Vec::new())
    }
}

/// T68 review 2, B1: the person stops the turn while the steering's media
/// loads at the explicit end (T57's twin of this test goes through
/// `after_tools`; this one pins the `at_explicit_end` call site). The
/// steering goes back to the queue; it never lands as a message the model
/// does not answer.
#[tokio::test]
async fn a_stop_while_steering_loads_at_the_end_leaves_it_queued() {
    let p = ScriptedProvider::new([
        end_call("end", EndTurnStatus::Complete),
        text_answer("never asked"),
    ]);
    let mut agent = with_policy(&p, true);
    let host = Arc::new(StopsWhileLoading::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let control = agent.control();
    host.control.set(control.clone()).unwrap();
    let mut first = true;
    let end = agent
        .run("go", &mut |ev| {
            if first && matches!(ev, LoopEvent::Assistant { .. }) {
                first = false;
                control.steer(STEER);
            }
        })
        .await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    assert_eq!(agent.control().take_queued().as_deref(), Some(STEER));
}

/// T68 merge review N3: a host's suspend while the sole EndTurn runs is not
/// the person's stop. The step still reaches its boundary, so steering queued
/// by then lands after the result before the turn ends.
#[tokio::test]
async fn a_suspend_during_the_end_lands_steering_after_the_result() {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let suspends = control.clone();
    let end_tool = FnTool::arc(END_TURN, true, move |_, _| {
        let control = suspends.get().expect("set before the turn ran").clone();
        async move {
            control.steer("one more thing");
            control.suspend();
            Ok(ToolOutput::text("complete"))
        }
    });
    let p = ScriptedProvider::new([
        end_call("end", EndTurnStatus::Complete),
        text_answer("never asked"),
    ]);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            explicit_end_turn: true,
            tools: Some(vec![end_tool]),
            ..Default::default()
        },
    );
    control.set(agent.control()).unwrap();

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "tool", "user"]
    );
    assert!(matches!(agent.history().last(),
        Some(Message::User(u)) if u.content == "one more thing"));
    assert_eq!(agent.control().take_queued(), None);
}
