//! Whether a stopped step leaves calls with no result is read from the
//! history, not from the turn's tokens: a stop that lands between two reads
//! of them (another worker's abort, on a multi-thread runtime) cannot land
//! a boundary after a call with no result, or end the turn with one open.
//! No hook runs inside those windows, so each test hands the boundary, or
//! the race's end and the turn's, a history that a stop left with a call
//! open.

use super::{
    super::{Raced, Turn},
    *,
};
use crate::{
    events::LoopEvent,
    run::{Journal, RunStore},
    session::INTERRUPTED,
};

/// "go", an answer calling c1 and c2, and c1's result: the step stopped
/// before c2 ran.
fn c2_left_open() -> Vec<Message> {
    let calls = [("c1", "Echo", json!({})), ("c2", "Echo", json!({}))];
    vec![
        Message::user("go"),
        Message::Assistant(tool_answer(&calls)),
        Message::Tool(echoed("c1")),
    ]
}

/// "go", an answer calling c1, and its result.
fn all_answered() -> Vec<Message> {
    vec![
        Message::user("go"),
        Message::Assistant(tool_answer(&[("c1", "Echo", json!({}))])),
        Message::Tool(echoed("c1")),
    ]
}

fn echoed(id: &str) -> ToolResultMessage {
    ToolResultMessage {
        tool_call_id: id.into(),
        tool_name: "Echo".into(),
        content: "echo".into(),
        is_error: false,
        media: Vec::new(),
    }
}

/// An agent holding `history`, with "more" queued as steering, and the
/// stop of the turn it is about to run.
fn holding(history: Vec<Message>) -> (Agent, CancellationToken) {
    let mut agent = agent(ScriptedProvider::new([]), Vec::new(), &ledger());
    agent.replace_history(history);
    agent.control().steer("more");
    let cancel = agent.control().begin().unwrap();
    (agent, cancel)
}

#[tokio::test(start_paused = true)]
async fn a_stop_after_the_cap_broke_the_batch_lands_nothing_after_the_call_it_left() {
    let (mut agent, cancel) = holding(c2_left_open());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = Turn::new(cancel, agent.guard(), &mut events);
    // The batch broke on the cap, then the human's stop landed.
    t.out_of_time.cancel();
    agent.control().abort();
    assert!(agent.tools_then_boundary(&[], &[], &mut t).await.is_none());
    assert_eq!(agent.history(), &c2_left_open()[..], "nothing landed");
    assert_eq!(agent.control().take_queued().as_deref(), Some("more"));
}

#[tokio::test(start_paused = true)]
async fn a_stop_inside_the_grace_after_the_step_ended_answers_the_call_it_left_interrupted() {
    let (mut agent, cancel) = holding(c2_left_open());
    let caps = agent.turn_caps().unwrap();
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = Turn::new(cancel, agent.guard(), &mut events);
    t.out_of_time.cancel();
    agent.control().abort();
    let end = agent.after_race(
        Raced::Cut {
            end: Some(None),
            caps,
        },
        &mut t,
    );
    let (end, over) = agent.end_turn(end.unwrap(), &mut t, std::time::Instant::now());
    assert_eq!((end.stop_reason, over), (StopReason::Aborted, true));
    check_pairs(agent.history().to_vec()).unwrap();
    let c2 = result(&agent, "c2");
    assert_eq!((c2.content.as_str(), c2.is_error), (INTERRUPTED, true));
}

/// A durable turn of `agent` on `cancel`.
fn journaled<'s>(
    agent: &Agent,
    cancel: CancellationToken,
    events: &'s mut Vec<LoopEvent>,
) -> Turn<'s> {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let journal = Journal::new(key.clone(), store.sink(&key));
    Turn::new(cancel, agent.guard(), events).journaled(journal, Usage::default())
}

#[tokio::test(start_paused = true)]
async fn the_human_s_stop_after_a_suspend_answers_the_calls_the_suspend_left() {
    let (mut agent, cancel) = holding(c2_left_open());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = journaled(&agent, cancel, &mut events);
    agent.control().suspend();
    agent.control().abort();
    let aborted = Some(TurnOutcome::new(StopReason::Aborted));
    let end = agent.after_race(Raced::Ended(aborted), &mut t);
    let (end, over) = agent.end_turn(end.unwrap(), &mut t, std::time::Instant::now());
    assert_eq!((end.stop_reason, over), (StopReason::Aborted, true));
    check_pairs(agent.history().to_vec()).unwrap();
    let c2 = result(&agent, "c2");
    assert_eq!((c2.content.as_str(), c2.is_error), (INTERRUPTED, true));
}

/// The turn `t` of `agent` ended on `Error`, with c2 open.
fn ended_on_an_error(agent: &mut Agent, t: &mut Turn<'_>) -> (TurnOutcome, bool) {
    let failed = TurnOutcome::error(StopReason::Error, "the hook failed");
    agent.end_turn(failed, t, std::time::Instant::now())
}

#[tokio::test(start_paused = true)]
async fn the_human_s_stop_over_an_error_ends_the_run_and_answers_its_calls() {
    let (mut agent, cancel) = holding(c2_left_open());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = journaled(&agent, cancel, &mut events);
    agent.control().suspend();
    agent.control().abort();
    let (end, over) = ended_on_an_error(&mut agent, &mut t);
    assert_eq!((end.stop_reason, over), (StopReason::Aborted, true));
    check_pairs(agent.history().to_vec()).unwrap();
    let c2 = result(&agent, "c2");
    assert_eq!((c2.content.as_str(), c2.is_error), (INTERRUPTED, true));
}

/// The human's stop marks itself the human's before it fires the turn's
/// token, so one that lands between `end_turn`'s two reads is seen marked
/// and not fired. Here the turn runs on a token of its own: the stop marks
/// without firing it.
#[tokio::test(start_paused = true)]
async fn the_human_s_stop_between_the_two_reads_ends_an_error_aborted() {
    let (mut agent, _) = holding(c2_left_open());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = journaled(&agent, CancellationToken::new(), &mut events);
    agent.control().abort();
    assert!(!t.cancel.is_cancelled(), "the turn's own token never fired");
    let (end, over) = ended_on_an_error(&mut agent, &mut t);
    assert_eq!((end.stop_reason, over), (StopReason::Aborted, true));
}

/// A suspend cut the turn short as it ended on an error: it ends aborted,
/// and the run, not over, leaves c2 to its resume.
#[tokio::test(start_paused = true)]
async fn a_suspend_over_an_error_ends_it_aborted_and_leaves_its_calls_to_the_resume() {
    let (mut agent, cancel) = holding(c2_left_open());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = journaled(&agent, cancel, &mut events);
    agent.control().suspend();
    let (end, over) = ended_on_an_error(&mut agent, &mut t);
    assert_eq!((end.stop_reason, over), (StopReason::Aborted, false));
    assert_eq!(agent.history(), &c2_left_open()[..], "c2 stays open");
}

/// A turn that ended on its own (a cap, an answer) keeps its ending under
/// the human's stop: nothing was cut short, and a cap that stopped it is
/// what the human needs to hear.
#[tokio::test(start_paused = true)]
async fn the_human_s_stop_after_a_turn_ended_on_its_own_keeps_its_ending() {
    let capped =
        TurnOutcome::error(StopReason::MaxTokens, "3 model calls").with_limit(Limit::TurnSteps(3));
    for ending in [capped, TurnOutcome::new(StopReason::EndTurn)] {
        let (mut agent, cancel) = holding(all_answered());
        let mut events: Vec<LoopEvent> = Vec::new();
        let mut t = journaled(&agent, cancel, &mut events);
        agent.control().abort();
        let ended = agent.end_turn(ending.clone(), &mut t, std::time::Instant::now());
        assert_eq!(ended, (ending, true));
    }
}

#[tokio::test(start_paused = true)]
async fn a_suspended_batch_whose_calls_all_answered_lands_its_steering() {
    let (mut agent, cancel) = holding(all_answered());
    let mut events: Vec<LoopEvent> = Vec::new();
    let mut t = journaled(&agent, cancel, &mut events);
    agent.control().suspend();
    assert!(agent.tools_then_boundary(&[], &[], &mut t).await.is_none());
    let last = agent.history().last().unwrap();
    assert!(
        matches!(last, Message::User(u) if u.content == "more"),
        "{last:?}"
    );
    assert_eq!(agent.control().take_queued(), None);
}
