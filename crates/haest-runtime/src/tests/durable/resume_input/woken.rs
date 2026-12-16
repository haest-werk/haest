//! What the human types while a durable turn waits: its wait over (an
//! event came), it goes on first; not over, the input ends the wait.

use super::*;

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
            assert_eq!(
                left,
                "came later".into(),
                "only what came later stays queued"
            );
            held_again(&mut rt, &model).await;
        } else {
            let left = control.take_queued().unwrap_or_default();
            assert!(
                !left.parts().iter().any(|p| p.text().contains(INPUT)),
                "{left:?}"
            );
        }
    }
}
