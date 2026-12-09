//! The person's stop between the turn's own work: their input waiting for
//! a turn of its own (behind the running one, behind a change, held back
//! between turns), what a turn left to run next, and the turn's own input
//! a conversation that goes on with a resumed turn first never read.

use std::{pin::pin, sync::Arc};

use futures::FutureExt as _;
use haest_core::{
    StopReason, ToolRef, Tools,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::json;
use tokio::sync::Notify;

use super::{BOTH, Esc, Running, SlowMarks, given_back, press, read};
use crate::{
    Control, Input, SessionError, start,
    tests::{hub, support::*, waits_then},
};

/// The person's input waits for a turn of its own behind the running one:
/// the stop gives it back. Without it, it runs next.
#[tokio::test]
async fn a_persons_input_queued_behind_the_turn_is_given_back() {
    for esc in BOTH {
        let go = Arc::new(Notify::new());
        let model = waits_then(&["first done", "next done"]);
        let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let session = start(Recorded::new(agent(&model, wait), 5), hub());
        let hold = within(session.hold()).await.unwrap();
        let first = session.send_input(Input::human("wait")).unwrap();
        let next = session.send_input(Input::human("next")).unwrap();
        drop(hold);
        eventually(|| model.requests().len() == 1).await;
        press(&session, &go, esc).await;
        let _ = within(first).await.unwrap();
        let next = within(next).await;
        assert!(given_back(esc, &next), "{esc:?}: {next:?}");
        assert_eq!(read(&model, "next"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}

/// The person's input waits behind a change that waits for the turn's end
/// (a clear): the stop gives it back, and the clear is still made.
#[tokio::test]
async fn a_persons_input_behind_a_waiting_change_is_given_back() {
    for esc in BOTH {
        let r = Running::start(&["first done", "after done"], |_| {}).await;
        let mut clear = pin!(r.session.control(Control::Clear));
        assert!((&mut clear).now_or_never().is_none(), "the clear waits");
        let after = r
            .session
            .send_input(Input::human("after the clear"))
            .unwrap();
        let _ = within(r.session.snapshot()).await.unwrap();
        r.esc(esc).await;
        let _ = within(r.first).await.unwrap();
        within(clear).await.unwrap();
        let after = within(after).await;
        assert!(given_back(esc, &after), "{esc:?}: {after:?}");
        assert_eq!(read(&r.model, "after the clear"), esc == Esc::Not);
        r.session.close().await;
    }
}

/// The turn ended with two of the person's steers still being rewritten;
/// the first goes in as the turn hands them on, then the stop comes: both
/// are given back, the one on the control and the one still being
/// rewritten. Without the stop they run next, together.
#[tokio::test]
async fn a_stop_while_the_turn_hands_on_its_steers_gives_them_all_back() {
    for esc in BOTH {
        let gate = Arc::new(Notify::new());
        let rewriter = SlowMarks(gate.clone());
        let r = Running::start(&["first done", "both answered"], |d| {
            d.rewriter = Some(rewriter.into());
        })
        .await;
        let one = r.session.send_input(Input::human("slow one")).unwrap();
        let two = r.session.send_input(Input::human("slow two")).unwrap();
        let _ = within(r.session.snapshot()).await.unwrap();
        r.go.notify_one();
        assert_eq!(
            within(r.first).await.unwrap().stop_reason,
            StopReason::EndTurn
        );
        gate.notify_one();
        eventually(|| r.control.queued() == 1).await;
        match esc {
            Esc::Pressed => within(r.session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => gate.notify_one(),
        }
        for (text, end) in [("one", within(one).await), ("two", within(two).await)] {
            assert!(given_back(esc, &end), "{esc:?} {text}: {end:?}");
            assert_eq!(read(&r.model, text), esc == Esc::Not, "{esc:?} {text}");
        }
        assert_eq!(
            r.control.queued(),
            0,
            "{esc:?}: nothing left on the control"
        );
        r.session.close().await;
    }
}

/// A hold keeps the person's input waiting between turns, and the stop
/// comes then: it is given back. Without the stop it runs once the hold
/// goes.
#[tokio::test]
async fn a_persons_input_held_back_is_given_back_at_a_stop_between_turns() {
    for esc in BOTH {
        let model = answers(&["held answered"]);
        let session = start(Recorded::new(agent(&model, Tools::new()), 5), hub());
        let hold = within(session.hold()).await.unwrap();
        let held = session.send_input(Input::human("held")).unwrap();
        let now = within(session.snapshot()).await.unwrap();
        assert_eq!(now.queued, 1, "it waits");
        match esc {
            Esc::Pressed => within(session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => drop(hold),
        }
        let held = within(held).await;
        assert!(given_back(esc, &held), "{esc:?}: {held:?}");
        assert_eq!(read(&model, "held"), esc == Esc::Not, "{esc:?}");
        let now = within(session.snapshot()).await.unwrap();
        assert_eq!(now.queued, 0, "{esc:?}: nothing waits");
        session.close().await;
    }
}

/// The person's steer was still being rewritten when the turn ended, so it
/// waits to run next; a hold keeps it waiting, and the stop comes then: it
/// is given back. Without the stop it runs once the hold goes, as the
/// person's, rewritten once.
#[tokio::test]
async fn a_persons_input_left_for_the_next_turn_is_given_back_at_a_stop_between_turns() {
    for esc in BOTH {
        let gate = Arc::new(Notify::new());
        let rewriter = SlowMarks(gate.clone());
        let r = Running::start(&["first done", "slow answered"], |d| {
            d.rewriter = Some(rewriter.into());
        })
        .await;
        let steered = r.session.send_input(Input::human("slow")).unwrap();
        let mut hold = Box::pin(r.session.hold());
        assert!((&mut hold).now_or_never().is_none(), "the hold waits");
        let _ = within(r.session.snapshot()).await.unwrap();
        r.go.notify_one();
        assert_eq!(
            within(r.first).await.unwrap().stop_reason,
            StopReason::EndTurn
        );
        gate.notify_one();
        eventually(|| r.control.queued() == 1).await;
        let hold = within(hold).await.unwrap();
        match esc {
            Esc::Pressed => press(&r.session, &r.go, esc).await,
            Esc::Not => drop(hold),
        }
        let steered = within(steered).await;
        assert!(given_back(esc, &steered), "{esc:?}: {steered:?}");
        assert_eq!(read(&r.model, "slow"), esc == Esc::Not, "{esc:?}");
        let log = r.log.lock().unwrap().clone();
        let ran = log.contains(&Asked::Human("[R] slow".into()));
        assert_eq!(
            ran,
            esc == Esc::Not,
            "{esc:?}: the person's, rewritten once: {log:?}"
        );
        assert!(!log.iter().any(|a| matches!(a, Asked::Gate(_))), "{log:?}");
        r.session.close().await;
    }
}

/// How the person stops the turn the conversation goes on with first.
#[derive(Debug, Clone, Copy)]
enum StopsIt {
    /// Through the session ([`Control::Interrupt`]).
    Session,
    /// On the control itself, as a host's own Ctrl+C does.
    Control,
    /// Not at all: the Wait call is let go.
    No,
}

/// The person's input starts a turn the conversation goes on with first
/// (a durable resume); the person stops that one, so the conversation puts
/// their input back on the control unread: it is given back, stopped
/// through the session or on the control. Without the stop it runs next.
#[tokio::test]
async fn the_turns_own_input_the_conversation_put_back_unread_is_given_back() {
    for stops in [StopsIt::Session, StopsIt::Control, StopsIt::No] {
        let go = Arc::new(Notify::new());
        let model = waits_then(&["went on", "typed answered"]);
        let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let mut driven = Recorded::new(agent(&model, wait), 5);
        driven.resumes = true;
        let control = driven.agent.control();
        let session = start(driven, hub());
        let typed = session.send_input(Input::human("typed")).unwrap();
        eventually(|| model.requests().len() == 1).await;
        match stops {
            StopsIt::Session => within(session.control(Control::Interrupt)).await.unwrap(),
            StopsIt::Control => control.abort(),
            StopsIt::No => go.notify_one(),
        }
        let typed = within(typed).await;
        let esc = match stops {
            StopsIt::No => Esc::Not,
            StopsIt::Session | StopsIt::Control => Esc::Pressed,
        };
        assert!(given_back(esc, &typed), "{stops:?}: {typed:?}");
        assert_eq!(read(&model, "typed"), esc == Esc::Not, "{stops:?}");
        assert_eq!(
            control.queued(),
            0,
            "{stops:?}: nothing left on the control"
        );
        session.close().await;
    }
}

/// Round 2 C-B2: what the last turn left unread holds the person's steer,
/// another program's input after it, and an arrival waits too. The next
/// turn is the person's, and its conversation goes on with a resumed turn
/// first; the person stops that one. Only the person's is given back: the
/// program's and the arrival run next. Without the stop all three are read.
#[tokio::test]
async fn a_stop_in_the_persons_leftover_turn_gives_back_only_theirs() {
    for esc in BOTH {
        let (go, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let wait = |id: &str| tool_answer(&[(id, "Wait", json!({}))]);
        let model = ScriptedProvider::new([
            wait("c1"),
            text_answer("first done"),
            wait("c2"),
            text_answer("went on"),
            text_answer("next"),
            text_answer("and next"),
        ]);
        let tools = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let mut driven = Recorded::new(agent(&model, tools), 5);
        driven.rewriter = Some(SlowMarks(gate.clone()).into());
        driven.resumes = true;
        let arrived = driven.arrived.clone();
        let session = start(driven, hub());
        let first = session.send_input(Input::agent("wait")).unwrap();
        eventually(|| model.requests().len() == 1).await;
        let mine = session.send_input(Input::human("slow mine")).unwrap();
        let theirs = session.send_input(Input::agent("theirs")).unwrap();
        let _ = within(session.snapshot()).await.unwrap();
        arrived.lock().unwrap().push("an arrival".into());
        go.notify_one();
        let _ = within(first).await.unwrap();
        gate.notify_one();
        // The person's turn goes on with its resumed one first: in its Wait.
        eventually(|| model.requests().len() == 3).await;
        press(&session, &go, esc).await;
        let mine = within(mine).await;
        assert!(given_back(esc, &mine), "{esc:?}: {mine:?}");
        let theirs = within(theirs).await;
        assert!(theirs.is_ok(), "{esc:?}: {theirs:?}");
        eventually(|| read(&model, "an arrival")).await;
        assert!(read(&model, "theirs"), "{esc:?}");
        assert_eq!(read(&model, "slow mine"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}

/// Round 2 C-B3: the conversation ends the turn saying it never read its
/// input though nobody stopped it (a durable turn it went on with first
/// failed before reading it): the input runs next, the person's as theirs,
/// rewritten once, another program's as it is, past the gate it passed
/// once. Its caller hears the turn that read it. Without that, it is read
/// at once.
#[tokio::test]
async fn input_a_turn_left_unread_without_a_stop_runs_next() {
    for human in [true, false] {
        for unread in [true, false] {
            let model = answers(&["went on", "read it"]);
            let mut driven = Recorded::new(agent(&model, Tools::new()), 5);
            driven.rewriter = Some(Marks.into());
            driven.leaves_unread = usize::from(unread);
            let log = driven.log.clone();
            let session = start(driven, hub());
            let input = if human {
                Input::human("typed")
            } else {
                Input::agent("typed")
            };
            let end = within(session.turn(input)).await;
            let case = format!("human {human}, unread {unread}");
            let ended = matches!(&end, Ok(e) if e.stop_reason == StopReason::EndTurn);
            assert!(ended, "{case}: {end:?}");
            assert!(read(&model, "typed"), "{case}");
            let log = log.lock().unwrap().clone();
            let rewritten =
                (log.iter()).any(|a| matches!(a, Asked::Human(t) if t == "[R] [R] typed"));
            assert!(!rewritten, "{case}: rewritten once: {log:?}");
            // Round 3 N4: another program's input passed the gate once; run
            // again as it is, it is not counted (nor nudged) twice.
            let gated = (log.iter()).filter(|a| matches!(a, Asked::Gate(_))).count();
            assert_eq!(gated, usize::from(!human), "{case}: gated once: {log:?}");
            session.close().await;
        }
    }
}

/// Round 4 C1: a conversation whose turns never read their input though
/// nobody stops them (a durable turn whose wait's end cannot be written,
/// or that waits again at once) runs it again once only. Left unread a
/// second time, the person's comes back unread, and another program's
/// caller hears that turn's end, which says so. It was run again as the
/// person's turn for good: the session never idle again.
#[tokio::test]
async fn input_no_turn_can_read_runs_again_once_only() {
    for human in [true, false] {
        let model = answers(&["went on", "went on again", "never"]);
        let mut driven = Recorded::new(agent(&model, Tools::new()), 5);
        driven.leaves_unread = usize::MAX;
        let log = driven.log.clone();
        let session = start(driven, hub());
        let input = if human {
            Input::human("typed")
        } else {
            Input::agent("typed")
        };
        let end = within(session.turn(input)).await;
        if human {
            assert!(matches!(end, Err(SessionError::Unread)), "{end:?}");
        } else {
            assert!(matches!(&end, Ok(e) if e.input_unread), "{end:?}");
        }
        let log = log.lock().unwrap().clone();
        let turns = (log.iter())
            .filter(|a| matches!(a, Asked::Human(_) | Asked::Run(_)))
            .count();
        assert_eq!(turns, 2, "human {human}: run twice: {log:?}");
        assert!(!read(&model, "typed"), "human {human}");
        within(session.settled()).await;
        session.close().await;
    }
    // The person stops another program's input's second run: that stop is
    // theirs, not a turn that cannot read it, so it is steered again and
    // runs, rather than its callers hearing the stopped turn's end.
    let go = Arc::new(Notify::new());
    let model = ScriptedProvider::new([
        text_answer("went on"),
        tool_answer(&[("c1", "Wait", json!({}))]),
        text_answer("ran"),
    ]);
    let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
    let mut driven = Recorded::new(agent(&model, wait), 5);
    driven.leaves_unread = 2;
    let session = start(driven, hub());
    let end = pin!(session.turn(Input::agent("typed")));
    let mut end = end.fuse();
    let asked = model.clone();
    let stalled = eventually(move || asked.requests().len() == 2);
    tokio::select! {
        () = stalled => {}
        end = &mut end => panic!("ended before its second run waited: {end:?}"),
    }
    press(&session, &go, Esc::Pressed).await;
    let end = within(end).await;
    assert!(
        matches!(&end, Ok(e) if e.stop_reason == StopReason::EndTurn),
        "{end:?}"
    );
    assert!(read(&model, "typed"));
    within(session.settled()).await;
    session.close().await;
}
