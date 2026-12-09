//! What the human types while a durable turn waits to go on (one a
//! resumed session stopped part way in, or one whose wait is over): the
//! turn goes on first, then the input runs as a turn of its own, unless the
//! human stopped the turn that went on: whatever that turn ended on (its
//! own answer too), also when the stop landed as it ended, and also when it
//! landed after, before the input started (T54). Stopped so, the turn says
//! it never read the input ([`TurnOutcome::input_unread`]), for the host to
//! give it back to the human (T57), nothing of it is left on the control,
//! and what the gate held for it is held again (round 3 C2).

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

/// Whether `end` says [`INPUT`] came back unread; nothing is left on
/// `rt`'s control either way.
fn given_back<U>(rt: &Runtime<U>, end: &TurnOutcome) -> bool {
    assert_eq!(
        rt.agent().control().queued(),
        0,
        "nothing is left on the control"
    );
    end.input_unread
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
/// input came back unread.
async fn typed_after_a_killed_turn(model: &ScriptedProvider, stop: Stop) -> (TurnOutcome, bool) {
    let fs = Arc::new(MemFs::new());
    let id = killed(&fs).await;
    let hang = HangWrites::default();
    let (mut rt, _) = built(&fs, true, model.resolver(), &hang, Resume::Id(id)).await;
    assert!(rt.unfinished_turn().is_some(), "the killed turn goes on");
    let mut sink = stopping(rt.agent().control(), stop);
    let end = rt.human_turn(INPUT, &mut sink).await;
    let back = given_back(&rt, &end);
    (end, back)
}

/// The human stops the turn that went on as its model call fails: the
/// turn ends aborted, the input never reaches the model and comes back
/// unread. Unstopped, the input runs after the error.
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
/// model either, and comes back unread. The human wanted to stop.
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
/// comes back unread. Unstopped, the input runs after the error.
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
            (
                end.stop_reason,
                reached(&model, INPUT),
                given_back(&rt, &end)
            ),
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

/// What the gate's label over what it held says, in part.
const HELD_LABEL: &str = "haest held until the human posted";

/// Round 3 C2: what the gate held for a human turn that never read its
/// input is the gate's again, as it was: held (nothing on the control, no
/// agent turn starts on it), the streak not ended (the next arrival is held
/// too), and the human's next turn carries all of it under one label.
async fn held_again<U: crate::Ui>(rt: &mut Runtime<U>, model: &ScriptedProvider) {
    let control = rt.agent().control();
    let left = control.take_queued().unwrap_or_default();
    assert!(
        !left.contains(ARRIVAL),
        "nothing goes on the control: {left}"
    );
    assert_eq!(rt.inbox().held(), 1, "held again");
    assert!(
        rt.inbox_mut().agent_turn("held next").is_none(),
        "the streak did not end"
    );
    assert_eq!(rt.next_agent_turn(), None, "no agent turn starts");
    let end = rt.human_turn("again", &mut |_: LoopEvent| {}).await;
    let asked = model.requests();
    let last = asked.last().expect("the next turn asks the model");
    let said: String = (last.messages.iter())
        .filter_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(said.matches(HELD_LABEL).count(), 1, "{end:?}: {said}");
    assert_eq!(said.matches(ARRIVAL).count(), 1, "{said}");
    assert!(
        said.contains("held next") && said.contains("again"),
        "{said}"
    );
}

/// The gate held an arrival until the human posted, so it rides in with
/// their input; the human stops the turn that went on: their input comes
/// back unread, and what the gate held is held again, as it was
/// ([`held_again`]). Unstopped, both reach the model.
#[tokio::test]
async fn what_the_gate_held_is_held_again_when_the_input_goes_back() {
    for stop in [Stop::AsTheModelIsAsked, Stop::No] {
        let fs = Arc::new(MemFs::new());
        let id = killed(&fs).await;
        let failed = error_answer("the stream broke");
        let model = ScriptedProvider::new([
            failed,
            text_answer("ran it"),
            text_answer("went on"),
            text_answer("answered again"),
        ]);
        let hang = HangWrites::default();
        let (mut rt, _) = built(&fs, true, model.resolver(), &hang, Resume::Id(id)).await;
        let held = (0..100).find(|_| rt.inbox_mut().agent_turn(ARRIVAL).is_none());
        assert!(held.is_some(), "the gate holds the arrival");
        let mut sink = stopping(rt.agent().control(), stop);
        let end = rt.human_turn(INPUT, &mut sink).await;
        let stopped = matches!(stop, Stop::AsTheModelIsAsked);
        assert_eq!(end.input_unread, stopped, "{stop:?}");
        let ran = (reached(&model, INPUT), reached(&model, ARRIVAL));
        assert_eq!(ran, (!stopped, !stopped), "{stop:?}");
        if stopped {
            held_again(&mut rt, &model).await;
        } else {
            assert_eq!(rt.agent().control().queued(), 0, "{stop:?}");
        }
    }
}

/// Round 3 C1: a turn waits, and the human types before its wait is over:
/// the input is steered in and the turn goes on, but its resume fails
/// before the turn reads anything (the session file cannot be read), with
/// no stop. The input comes back unread and nothing of it is left on the
/// control to run later as a turn the human did not start.
#[tokio::test]
async fn a_resume_that_fails_before_reading_the_input_leaves_it_unread() {
    let disk = Faulty::new();
    let wait = json!({"event": "go", "reason": "the go"});
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", wait)]),
        text_answer("went on"),
        text_answer("ran it"),
    ]);
    let inputs = crate::RuntimeInputs::new(waits::durable(), crate::World::files(disk.clone()))
        .with_models(model.resolver());
    let built = crate::build(
        inputs,
        crate::testkit::Recorded::default(),
        crate::testkit::Deny,
        crate::BuildOptions::default(),
    );
    let mut rt = built.await.unwrap();
    waits::turn_that_waits(&mut rt).await;
    // The wait's end is written, then the resume's first read fails.
    let refuses = disk.clone();
    disk.on_next_append(move || refuses.refuse_next_read());
    let end = rt.human_turn(INPUT, &mut |_: LoopEvent| {}).await;
    assert!(!reached(&model, INPUT), "{end:?}");
    assert!(end.input_unread, "{end:?}");
    assert_eq!(rt.agent().control().queued(), 0, "nothing is left queued");
    assert_eq!(rt.next_agent_turn(), None, "no agent turn starts on it");
}

/// A turn waits for an event, the event comes, and the human types before
/// the turn went on: it goes on first. The human stops it as its model
/// call fails: the input never reaches the model, and comes back unread.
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
            (
                end.stop_reason,
                reached(&model, INPUT),
                given_back(&rt, &end)
            ),
            (ends_on, runs, !runs),
            "{stop:?}: {end:?}"
        );
    }
}

/// Round 3 N7: a turn waits for an event, the event comes, and the human
/// types before the turn went on: it goes on first, and waits again. The
/// input ends that wait as it ends any wait not over (steered in), so the
/// turn reads it, and the human is not told it waits again (round 4 N5).
/// Handed back to run next instead, a wait already due again by then would
/// go on and wait again, each turn, forever. Stopped as it ends waiting
/// again, the input comes back unread and the new wait stays: the stop is
/// no message ending it (round 4 N5).
#[tokio::test]
async fn a_woken_turn_that_waits_again_reads_the_input() {
    for stopped in [false, true] {
        let fs = Arc::new(MemFs::new());
        let go = json!({"event": "go", "reason": "the go"});
        let again = json!({"event": "again", "reason": "the next"});
        let model = ScriptedProvider::new([
            tool_answer(&[("w1", "Wait", go)]),
            tool_answer(&[("w2", "Wait", again)]),
            text_answer("read it"),
        ]);
        let mut rt = waits::built(&fs, waits::durable(), &model, Resume::New).await;
        waits::turn_that_waits(&mut rt).await;
        rt.wake("go", Value::Null).await.unwrap();
        let stop = if stopped {
            Stop::AsTheTurnEnds
        } else {
            Stop::No
        };
        let mut sink = stopping(rt.agent().control(), stop);
        let end = rt.human_turn(INPUT, &mut sink).await;
        rt.hooks().flush().await;
        let case = format!("stopped {stopped}: {end:?}");
        assert_eq!(reached(&model, INPUT), !stopped, "{case}");
        assert_eq!(given_back(&rt, &end), stopped, "{case}");
        let waits_for = rt.waiting().and_then(|w| w.event.clone());
        if stopped {
            assert_eq!(waits_for.as_deref(), Some("again"), "{case}");
        } else {
            assert_eq!(end.stop_reason, StopReason::EndTurn, "{case}");
            assert_eq!(waits_for, None, "{case}");
            let said = rt.ui().infos();
            let waiting = said.iter().filter(|l| l.starts_with("Waiting")).count();
            assert_eq!(waiting, 1, "only the first wait is told: {said:?}");
        }
    }
}

/// What lands while the wait's end is written, in [`a_stop_while_the_waits_end_is_written_keeps_the_input_from_running`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AsItIsWritten {
    /// The human's stop.
    Stop,
    /// A host's suspend: between turns it stops nothing.
    Suspend,
    /// Nothing.
    Nothing,
}

/// T57 B4: a turn waits for an event, and the human types before it comes:
/// the wait ends early, its end is written, and the turn goes on with the
/// input. The human's stop lands while that end is written, before any
/// turn began: the input never reaches the model and comes back unread,
/// and the turn that went on ends aborted. A suspend there stops nothing,
/// and without either the input is read.
#[tokio::test]
async fn a_stop_while_the_waits_end_is_written_keeps_the_input_from_running() {
    for lands in [
        AsItIsWritten::Stop,
        AsItIsWritten::Suspend,
        AsItIsWritten::Nothing,
    ] {
        let disk = Faulty::new();
        let wait = json!({"event": "go", "reason": "the go"});
        let model =
            ScriptedProvider::new([tool_answer(&[("w1", "Wait", wait)]), text_answer("read it")]);
        let inputs = crate::RuntimeInputs::new(waits::durable(), crate::World::files(disk.clone()))
            .with_models(model.resolver());
        let built = crate::build(
            inputs,
            crate::testkit::Recorded::default(),
            crate::testkit::Deny,
            crate::BuildOptions::default(),
        );
        let mut rt = built.await.unwrap();
        waits::turn_that_waits(&mut rt).await;
        let control = rt.agent().control();
        let stops = control.clone();
        match lands {
            AsItIsWritten::Stop => disk.on_next_append(move || stops.abort()),
            AsItIsWritten::Suspend => disk.on_next_append(move || stops.suspend()),
            AsItIsWritten::Nothing => {}
        }
        let end = rt.human_turn(INPUT, &mut |_: LoopEvent| {}).await;
        let stopped = lands == AsItIsWritten::Stop;
        assert_eq!(reached(&model, INPUT), !stopped, "{lands:?}: {end:?}");
        assert_eq!(end.input_unread, stopped, "{lands:?}: {end:?}");
        assert_eq!(
            control.queued(),
            0,
            "{lands:?}: nothing is left on the control"
        );
        if stopped {
            assert_eq!(end.stop_reason, StopReason::Aborted, "{end:?}");
        }
    }
}

/// Round 2 N4, round 3 C2: a turn waits for an event, the gate holds an
/// arrival, and the human types before the event comes: their input and
/// what the gate held are steered into the turn as it goes on. The human's
/// stop lands while the wait's end is written, and more is steered as the
/// stopped turn ends. The input comes back unread; what the gate held is
/// taken off the control with it and held again ([`held_again`]), and
/// what came later stays queued. Without the stop both are read.
#[tokio::test]
async fn what_the_gate_held_is_held_again_when_a_waiting_turn_is_stopped() {
    for stopped in [true, false] {
        let disk = Faulty::new();
        let wait = json!({"event": "go", "reason": "the go"});
        let model = ScriptedProvider::new([
            tool_answer(&[("w1", "Wait", wait)]),
            text_answer("read it"),
            text_answer("went on"),
            text_answer("answered again"),
        ]);
        let inputs = crate::RuntimeInputs::new(waits::durable(), crate::World::files(disk.clone()))
            .with_models(model.resolver());
        let built = crate::build(
            inputs,
            crate::testkit::Recorded::default(),
            crate::testkit::Deny,
            crate::BuildOptions::default(),
        );
        let mut rt = built.await.unwrap();
        waits::turn_that_waits(&mut rt).await;
        let held = (0..100).find(|_| rt.inbox_mut().agent_turn(ARRIVAL).is_none());
        assert!(held.is_some(), "the gate holds the arrival");
        let control = rt.agent().control();
        if stopped {
            let stops = control.clone();
            disk.on_next_append(move || stops.abort());
        }
        let later = control.clone();
        let mut sink = move |ev: LoopEvent| {
            if matches!(ev, LoopEvent::TurnEnd { .. }) {
                later.steer("came later");
            }
        };
        let end = rt.human_turn(INPUT, &mut sink).await;
        assert_eq!(end.input_unread, stopped, "stopped {stopped}: {end:?}");
        assert_eq!(reached(&model, ARRIVAL), !stopped, "stopped {stopped}");
        if stopped {
            let left = control.take_queued().unwrap_or_default();
            assert_eq!(left, "came later", "only what came later stays queued");
            held_again(&mut rt, &model).await;
        } else {
            let left = control.take_queued().unwrap_or_default();
            assert!(!left.contains(INPUT), "{left}");
        }
    }
}
