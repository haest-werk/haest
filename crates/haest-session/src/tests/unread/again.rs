//! The turn's own input a turn left unread with no stop (a conversation
//! that goes on with a resumed turn first, which failed before reading
//! it): it runs next, once only, and a stop in that second run is the
//! person's like any other.

use std::{pin::pin, sync::Arc};

use futures::FutureExt as _;
use haest_core::{
    StopReason, ToolRef, Tools,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::json;
use tokio::sync::Notify;

use super::{Esc, press, read};
use crate::{
    Input, SessionError, start,
    tests::{hub, support::*},
};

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
            assert!(matches!(end, Err(SessionError::Unreadable)), "{end:?}");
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
