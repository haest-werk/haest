//! When the first frame waits for the history, and how long; and what it
//! says when it is drawn without it.

use super::*;

/// Attached while a turn runs, no history was asked: the first frame is
/// the ring's, drawn once it is in, and a gap it starts with is said as
/// what it is here, not as a terminal that fell behind.
#[test]
fn while_a_turn_runs_the_ring_alone_is_drawn_at_once() {
    let ring = vec![
        gap(7),
        status(8, State::Running),
        went_by(9, 3, said("clean up")),
    ];
    let running = Earlier::Missing(Alone::Running);
    let mut catching = Catching::new(SID.into(), now(State::Running, 9), running, "e".into());
    for frame in ring {
        assert!(matches!(take(&mut catching, frame), Taken::Nothing));
    }
    let Taken::First(first) = take(&mut catching, reply(9, "e", None)) else {
        panic!("drawn once the ring is in");
    };
    let all = [
        "notice",
        "status running",
        "user clean up",
        "status running",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
    assert_eq!(first_notice(&first), Alone::Running.said());
    let next = status(10, State::Idle);
    assert!(matches!(take(&mut catching, next), Taken::Frame(_)));
}

/// A turn that starts after the snapshot holds the history back until it
/// ends, and it may wait on this terminal: the ring is drawn without it,
/// and its reply, when it comes, shows nothing.
#[test]
fn a_turn_started_after_the_snapshot_draws_the_ring_without_the_history() {
    let mut catching = asked(now(State::Idle, 4));
    assert!(matches!(
        take(&mut catching, reply(4, "e", None)),
        Taken::Nothing
    ));
    let Taken::First(first) = take(&mut catching, status(5, State::Running)) else {
        panic!("drawn without the history");
    };
    assert_eq!(drawn(&first), ["status idle", "status running", "notice"]);
    let late = reply(20, "h", Some(history(20, &two_turns(), Some(&numbered(4)))));
    assert!(matches!(take(&mut catching, late), Taken::Nothing));
}

/// Attached during the human's /compact, the session is busy and no turn
/// runs: the history is not asked (it would wait for the compaction), and
/// the first frame says the session is busy, as it does when the history
/// did not come, never that a turn runs. A turn still says a turn runs.
#[test]
fn attached_during_a_compaction_the_session_is_busy_and_no_turn_runs() {
    assert_eq!(Alone::of(State::Compacting), Some(Alone::Busy));
    assert_eq!(Alone::of(State::Running), Some(Alone::Running));
    assert_eq!(Alone::of(State::Idle), None);
}

/// A /compact that starts after the snapshot holds the history back until
/// it ends, as a turn does: the ring is drawn at once without it, saying
/// the session is busy (no turn runs), as when attached during one; the
/// history's reply, when it comes, shows nothing.
#[test]
fn a_compaction_started_after_the_snapshot_draws_the_ring_at_once() {
    let mut catching = asked(now(State::Idle, 4));
    for frame in [gap(3), reply(4, "e", None)] {
        assert!(matches!(take(&mut catching, frame), Taken::Nothing));
    }
    let Taken::First(first) = take(&mut catching, status(5, State::Compacting)) else {
        panic!("drawn at once, without the history");
    };
    let all = ["notice", "status idle", "status compacting", "notice"];
    assert_eq!(drawn(&first), all);
    assert_eq!(first_notice(&first), Alone::Busy.said());
    let late = reply(20, "h", Some(history(20, &two_turns(), Some(&numbered(4)))));
    assert!(matches!(take(&mut catching, late), Taken::Nothing));
}

/// Between turns, something else holds the session (a host's job, an
/// idle tick): its history does not come. The first frame waits for it a
/// while once the ring is in, and no longer: given up, it is the ring's
/// frames, saying why the earlier turns are not shown; the history's
/// reply, when it comes, shows nothing.
#[test]
fn a_history_that_does_not_come_is_given_up_once_the_ring_is_in() {
    let mut catching = asked(now(State::Idle, 9));
    for frame in [gap(7), went_by(8, 5, said("three")), status(9, State::Idle)] {
        assert!(matches!(take(&mut catching, frame), Taken::Nothing));
    }
    assert_eq!(catching.deadline(), None, "no wait before the ring is in");
    let at = Instant::now();
    assert!(matches!(
        catching.take(reply(9, "e", None), at),
        Taken::Nothing
    ));
    assert_eq!(catching.deadline(), Some(at + HISTORY_WAIT));
    // A frame that comes later moves no deadline.
    let later = at + Duration::from_secs(2);
    let frame = went_by(10, 6, said("four"));
    assert!(matches!(catching.take(frame, later), Taken::Nothing));
    assert_eq!(catching.deadline(), Some(at + HISTORY_WAIT));

    let Taken::First(first) = catching.give_up() else {
        panic!("drawn without the history");
    };
    let all = [
        "notice",
        "user three",
        "status idle",
        "status idle",
        "user four",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
    assert_eq!(first_notice(&first), Alone::Busy.said());
    assert_eq!(catching.deadline(), None);
    let late = reply(30, "h", Some(history(30, &two_turns(), Some(&numbered(4)))));
    assert!(matches!(take(&mut catching, late), Taken::Nothing));
    assert!(matches!(catching.give_up(), Taken::Nothing));
}

/// The stream ends before the first frame is whole: what came of it is
/// drawn, once.
#[test]
fn a_stream_that_ends_draws_what_came() {
    let mut catching = asked(now(State::Idle, 3));
    for frame in [gap(2), went_by(3, 4, said("last words"))] {
        assert!(matches!(take(&mut catching, frame), Taken::Nothing));
    }
    let Taken::First(first) = catching.flush() else {
        panic!("drawn as the stream ended");
    };
    assert_eq!(
        drawn(&first),
        ["notice", "user last words", "status idle", "notice"]
    );
    assert_eq!(first_notice(&first), Alone::Ended.said());
    assert!(matches!(catching.flush(), Taken::Nothing));
}

/// A history refused says the session's reason; one this haest cannot
/// read says so; and each reason the earlier turns are missing is said
/// apart from the others.
#[test]
fn the_first_frame_says_why_the_earlier_turns_are_missing() {
    let ring_then = |answer: Frame| vec![gap(5), reply(6, "e", None), answer];
    let refused: Reply = Reply::refused("h", "the session is closing").into();
    let refused = wire_frame(6, Outbound::Reply(refused));
    let first = first_of(&mut asked(now(State::Idle, 6)), ring_then(refused));
    assert!(
        first_notice(&first).contains("the session is closing"),
        "{}",
        first_notice(&first)
    );
    let unreadable = reply(6, "h", Some(json!({"seq": "six"})));
    let first = first_of(&mut asked(now(State::Idle, 6)), ring_then(unreadable));
    assert_eq!(first_notice(&first), Alone::Unreadable.said());
    let reasons = [
        Alone::Running,
        Alone::Busy,
        Alone::Unknown,
        Alone::Ended,
        Alone::Unreadable,
        Alone::Refused("the session is closing".into()),
    ];
    let said: Vec<String> = reasons.iter().map(Alone::said).collect();
    for (i, one) in said.iter().enumerate() {
        assert!(!said[i + 1..].contains(one), "{one}");
    }
}

/// A fresh session: nothing to draw but how it stands; another request's
/// reply that came meanwhile keeps its place.
#[test]
fn a_fresh_session_draws_only_how_it_stands() {
    let came = vec![
        reply(0, "inventory", None),
        reply(0, "e", None),
        reply(0, "h", Some(history(0, &[], Some(&[])))),
    ];
    let first = first_of(&mut asked(now(State::Idle, 0)), came);
    assert_eq!(drawn(&first), ["reply inventory", "status idle", "notice"]);
}
