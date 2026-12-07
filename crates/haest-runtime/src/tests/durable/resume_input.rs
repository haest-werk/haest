//! What the human types while a durable turn waits to go on (one a
//! resumed session stopped part way in, or one whose wait is over): the
//! turn goes on first, then the input runs as a turn of its own, unless the
//! human stopped the turn that went on: whatever that turn ended on (its
//! own answer too), also when the stop landed as it ended, and also when it
//! landed after, before the input started (T54). Stopped so, the input goes
//! back on the control unread, apart from what the gate held for it, for
//! the host to give back to the human (T57).

use std::sync::Arc;

use haest_core::{
    AgentControl, LoopEvent, Message, StopReason, TurnOutcome,
    fs::MemFs,
    testing::{ScriptedProvider, error_answer, text_answer, tool_answer},
};
use serde_json::{Value, json};

use super::resumes::{HangWrites, built, built_over, killed_mid_write};
use crate::{
    Resume, Runtime,
    tests::{rewind::faulty::Faulty, waits},
};

/// What the human types.
const INPUT: &str = "and now the next thing";

/// What arrived for the conversation, and its gate held until the human posted.
const ARRIVAL: &str = "a message from another conversation";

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

/// Whether `text` reached `model`.
fn reached(model: &ScriptedProvider, text: &str) -> bool {
    let input = |m: &Message| matches!(m, Message::User(u) if u.content.contains(text));
    model
        .requests()
        .iter()
        .any(|r| r.messages.iter().any(input))
}

/// Whether [`INPUT`] is back on `rt`'s control unread, alone: taken back
/// now ([`AgentControl::withdraw`]), nothing else is left there.
fn taken_back<U>(rt: &Runtime<U>) -> bool {
    let control = rt.agent().control();
    let back = control.withdraw(INPUT);
    assert_eq!(control.queued(), 0, "nothing else is left on the control");
    back
}

/// A session whose durable turn was killed as its Write ran, over `fs`:
/// its id.
async fn killed(fs: &Arc<MemFs>) -> String {
    let hang = HangWrites::default();
    let write = json!({"file_path": "/w/a.txt", "content": "a"});
    killed_mid_write(fs, &hang, (true, Resume::New), ("call-1", write), "first").await
}

/// [`killed`], resumed with `model`: the human types [`INPUT`] and stops
/// the turn that goes on where `stop` says. How it ended, and whether the
/// input is back on the control.
async fn typed_after_a_killed_turn(model: &ScriptedProvider, stop: Stop) -> (TurnOutcome, bool) {
    let fs = Arc::new(MemFs::new());
    let id = killed(&fs).await;
    let hang = HangWrites::default();
    let (mut rt, _) = built(&fs, true, model.resolver(), &hang, Resume::Id(id)).await;
    assert!(rt.unfinished_turn().is_some(), "the killed turn goes on");
    let mut sink = stopping(rt.agent().control(), stop);
    let end = rt.human_turn(INPUT, &mut sink).await;
    (end, taken_back(&rt))
}

/// The human stops the turn that went on as its model call fails: the
/// turn ends aborted, the input never reaches the model and is back on the
/// control. Unstopped, the input runs after the error.
#[tokio::test]
async fn a_stop_of_a_resumed_turn_that_failed_keeps_the_input_from_running() {
    let cases = [
        (Stop::AsTheModelIsAsked, StopReason::Aborted, false),
        (Stop::No, StopReason::EndTurn, true),
    ];
    for (stop, ends_on, runs) in cases {
        let failed = error_answer("the stream broke");
        let model = ScriptedProvider::new([failed, text_answer("ran it")]);
        let (end, back) = typed_after_a_killed_turn(&model, stop).await;
        assert_eq!(
            (end.stop_reason, reached(&model, INPUT), back),
            (ends_on, runs, !runs),
            "{stop:?}: {end:?}"
        );
    }
}

/// The turn that went on ends on its own answer, and the human's stop
/// lands as it ends, too late for its run: the input never reaches the
/// model either, and is back on the control. The human wanted to stop.
#[tokio::test]
async fn a_stop_landing_as_a_resumed_turn_ends_keeps_the_input_from_running() {
    for (stop, runs) in [(Stop::AsTheTurnEnds, false), (Stop::No, true)] {
        let model = ScriptedProvider::new([text_answer("went on"), text_answer("ran it")]);
        let (end, back) = typed_after_a_killed_turn(&model, stop).await;
        let ends = (end.stop_reason, reached(&model, INPUT), back);
        assert_eq!(
            ends,
            (StopReason::EndTurn, runs, !runs),
            "{stop:?}: {end:?}"
        );
    }
}

/// The turn that went on failed on its own, and the human's stop lands
/// after its run returned, while its end is read from the session file,
/// before the input starts (T54): the input never reaches the model, and
/// is back on the control. Unstopped, the input runs after the error.
#[tokio::test]
async fn a_stop_after_a_resumed_turn_returned_keeps_the_input_from_running() {
    for stopped in [true, false] {
        let disk = Faulty::new();
        let id = killed(&Arc::new(disk.mem.clone())).await;
        let model =
            ScriptedProvider::new([error_answer("the stream broke"), text_answer("ran it")]);
        let hang = HangWrites::default();
        let (mut rt, _) =
            built_over(disk.clone(), true, model.resolver(), &hang, Resume::Id(id)).await;
        let control = rt.agent().control();
        // At the turn's end, its run still running: the next read is its
        // end's, once the run returned.
        let mut armed = stopped.then_some((disk, control));
        let mut sink = move |ev: LoopEvent| {
            if matches!(ev, LoopEvent::TurnEnd { .. })
                && let Some((disk, control)) = armed.take()
            {
                disk.on_next_read(move || control.abort());
            }
        };
        let end = rt.human_turn(INPUT, &mut sink).await;
        assert_eq!(
            (end.stop_reason, reached(&model, INPUT), taken_back(&rt)),
            (
                if stopped {
                    StopReason::Error
                } else {
                    StopReason::EndTurn
                },
                !stopped,
                stopped
            ),
            "stopped {stopped}: {end:?}"
        );
    }
}

/// The gate held an arrival until the human posted, so it rides in with
/// their input; the human stops the turn that went on: their input is back
/// on the control on its own, and what the gate held stays there, to run
/// next. Unstopped, both reach the model.
#[tokio::test]
async fn what_the_gate_held_stays_when_the_input_goes_back() {
    for stop in [Stop::AsTheModelIsAsked, Stop::No] {
        let fs = Arc::new(MemFs::new());
        let id = killed(&fs).await;
        let failed = error_answer("the stream broke");
        let model = ScriptedProvider::new([failed, text_answer("ran it")]);
        let hang = HangWrites::default();
        let (mut rt, _) = built(&fs, true, model.resolver(), &hang, Resume::Id(id)).await;
        let held = (0..100).find(|_| rt.inbox_mut().agent_turn(ARRIVAL).is_none());
        assert!(held.is_some(), "the gate holds the arrival");
        let mut sink = stopping(rt.agent().control(), stop);
        let _ = rt.human_turn(INPUT, &mut sink).await;
        let control = rt.agent().control();
        let stopped = matches!(stop, Stop::AsTheModelIsAsked);
        assert_eq!(control.withdraw(INPUT), stopped, "{stop:?}");
        let left = control.take_queued().unwrap_or_default();
        assert_eq!(left.contains(ARRIVAL), stopped, "{stop:?}: {left}");
        assert!(!left.contains(INPUT), "{stop:?}: {left}");
        let ran = (reached(&model, INPUT), reached(&model, ARRIVAL));
        assert_eq!(ran, (!stopped, !stopped), "{stop:?}");
    }
}

/// A turn waits for an event, the event comes, and the human types before
/// the turn went on: it goes on first. The human stops it as its model
/// call fails: the input never reaches the model, and is back on the
/// control.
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
            (end.stop_reason, reached(&model, INPUT), taken_back(&rt)),
            (ends_on, runs, !runs),
            "{stop:?}: {end:?}"
        );
    }
}
