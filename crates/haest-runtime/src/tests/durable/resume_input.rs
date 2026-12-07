//! What the human types while a durable turn waits to go on (one a
//! resumed session stopped part way in, or one whose wait is over): the
//! turn goes on first, then the input runs as a turn of its own, unless the
//! human stopped the turn that went on: whatever that turn ended on (its
//! own answer too), and also when the stop landed as it ended.

use std::sync::Arc;

use haest_core::{
    AgentControl, LoopEvent, Message, StopReason, TurnOutcome,
    fs::MemFs,
    testing::{ScriptedProvider, error_answer, text_answer, tool_answer},
};
use serde_json::{Value, json};

use super::resumes::{HangWrites, built, killed_mid_write};
use crate::{Resume, tests::waits};

/// What the human types.
const INPUT: &str = "and now the next thing";

/// Where the human presses stop during the turn that goes on, once.
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// Never.
    No,
    /// As the turn asks the model.
    AsTheModelIsAsked,
    /// As the turn ends: on its `TurnEnd`, after its run read its stop.
    AsTheTurnEnds,
}

/// A sink that presses the human's stop on `control` where `stop` says.
fn stopping(control: AgentControl, stop: Stop) -> impl FnMut(LoopEvent) + Send {
    let mut control = Some(control);
    move |ev| {
        let here = match stop {
            Stop::No => false,
            Stop::AsTheModelIsAsked => matches!(ev, LoopEvent::ModelStart { .. }),
            Stop::AsTheTurnEnds => matches!(ev, LoopEvent::TurnEnd { .. }),
        };
        if here && let Some(control) = control.take() {
            control.abort();
        }
    }
}

/// Whether [`INPUT`] reached `model`.
fn reached(model: &ScriptedProvider) -> bool {
    let input = |m: &Message| matches!(m, Message::User(u) if u.content.contains(INPUT));
    model
        .requests()
        .iter()
        .any(|r| r.messages.iter().any(input))
}

/// A session whose durable turn was killed as its Write ran, resumed with
/// `model`: the human types [`INPUT`] and stops the turn that goes on
/// where `stop` says.
async fn typed_after_a_killed_turn(model: &ScriptedProvider, stop: Stop) -> TurnOutcome {
    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    let write = json!({"file_path": "/w/a.txt", "content": "a"});
    let id = killed_mid_write(&fs, &hang, (true, Resume::New), ("call-1", write), "first").await;
    let (mut rt, _) = built(&fs, true, model.resolver(), &hang, Resume::Id(id)).await;
    assert!(rt.unfinished_turn().is_some(), "the killed turn goes on");
    let mut sink = stopping(rt.agent().control(), stop);
    rt.human_turn(INPUT, &mut sink).await
}

/// The human stops the turn that went on as its model call fails: the
/// turn ends aborted, and the input never reaches the model. Unstopped,
/// the input runs after the error.
#[tokio::test]
async fn a_stop_of_a_resumed_turn_that_failed_keeps_the_input_from_running() {
    let cases = [
        (Stop::AsTheModelIsAsked, StopReason::Aborted, false),
        (Stop::No, StopReason::EndTurn, true),
    ];
    for (stop, ends_on, runs) in cases {
        let failed = error_answer("the stream broke");
        let model = ScriptedProvider::new([failed, text_answer("ran it")]);
        let end = typed_after_a_killed_turn(&model, stop).await;
        assert_eq!(
            (end.stop_reason, reached(&model)),
            (ends_on, runs),
            "{stop:?}: {end:?}"
        );
    }
}

/// The turn that went on ends on its own answer, and the human's stop
/// lands as it ends, too late for its run: the input never reaches the
/// model either. The human wanted to stop.
#[tokio::test]
async fn a_stop_landing_as_a_resumed_turn_ends_keeps_the_input_from_running() {
    for (stop, runs) in [(Stop::AsTheTurnEnds, false), (Stop::No, true)] {
        let model = ScriptedProvider::new([text_answer("went on"), text_answer("ran it")]);
        let end = typed_after_a_killed_turn(&model, stop).await;
        let ends = (end.stop_reason, reached(&model));
        assert_eq!(ends, (StopReason::EndTurn, runs), "{stop:?}: {end:?}");
    }
}

/// A turn waits for an event, the event comes, and the human types before
/// the turn went on: it goes on first. The human stops it as its model
/// call fails: the input never reaches the model.
#[tokio::test]
async fn a_stop_of_a_woken_turn_that_failed_keeps_the_input_from_running() {
    let cases = [
        (Stop::AsTheModelIsAsked, StopReason::Aborted, false),
        (Stop::No, StopReason::EndTurn, true),
    ];
    for (stop, ends_on, runs) in cases {
        let fs = Arc::new(MemFs::new());
        let wait = json!({"event": "go", "reason": "the go"});
        let model = ScriptedProvider::new([
            tool_answer(&[("w1", "Wait", wait)]),
            error_answer("the stream broke"),
            text_answer("ran it"),
        ]);
        let mut rt = waits::built(&fs, waits::durable(), &model, Resume::New).await;
        waits::turn_that_waits(&mut rt).await;
        rt.wake("go", Value::Null).await.unwrap();
        let mut sink = stopping(rt.agent().control(), stop);
        let end = rt.human_turn(INPUT, &mut sink).await;
        assert_eq!(
            (end.stop_reason, reached(&model)),
            (ends_on, runs),
            "{stop:?}: {end:?}"
        );
    }
}
