use std::sync::{Arc, Mutex};

use super::*;

// Two agents answering each other start turns forever; the gate is what ends that.
fn gate(cap: u32) -> (AgentTurnGate, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let into = notices.clone();
    let g = AgentTurnGate::new(cap, move |n| into.lock().unwrap().push(n.to_string()));
    (g, notices)
}

/// Each part of `input`: whose (`note` for haest's own) and its text.
fn parts(input: &TurnInput) -> Vec<(&'static str, &str)> {
    let kind = |p: &InputPart| match p {
        InputPart::Note(_) => "note",
        _ => "message",
    };
    input.parts().iter().map(|p| (kind(p), p.text())).collect()
}

#[test]
fn what_a_sender_took_back_is_held_no_more() {
    let (mut g, _) = gate(1);
    assert!(g.agent_turn("m1").is_some());
    for held in [&["old", "kept"][..], &["old"]] {
        let input = held.iter().map(|text| InputPart::Message((*text).into()));
        assert_eq!(g.agent_turn(input.collect::<TurnInput>()), None);
    }
    g.retain(|part| part.text() != "old");
    assert_eq!(g.held(), 1, "a turn with nothing left is gone");
    let input = g.human("hi");
    assert_eq!(parts(&input)[1..], [("message", "kept"), ("message", "hi")]);
}

/// T177: from half the cap the reminder is haest's own note ahead of the
/// turn's input, never a prefix inside it: the arrival's message stays
/// exactly what it was.
#[test]
fn agent_turns_run_carry_a_note_from_half_the_cap_and_are_held_at_the_cap() {
    let (mut g, notices) = gate(4);
    assert_eq!(parts(&g.agent_turn("m1").unwrap()), [("message", "m1")]);
    let nudged = g.agent_turn("m2").unwrap();
    let [("note", note), ("message", "m2")] = parts(&nudged)[..] else {
        panic!("not a note, then the message: {nudged:?}");
    };
    assert!(note.contains("This is turn 2 in a row"), "{note}");
    assert!(note.contains("At 4 haest holds"), "{note}");
    assert!(g.agent_turn("m3").is_some());
    assert!(g.agent_turn("m4").is_some());
    assert_eq!(g.agent_turn("m5"), None);
    assert_eq!(g.agent_turn("m6"), None);
    assert_eq!(notices.lock().unwrap().len(), 1);
}

/// A turn of several arrivals keeps them apart, behind the note.
#[test]
fn a_turn_of_several_arrivals_keeps_each_its_own_message() {
    let (mut g, _) = gate(2);
    let two = TurnInput::new()
        .with_message("a job ended")
        .with_message("a reply");
    let ran = g.agent_turn(two).unwrap();
    assert_eq!(
        parts(&ran)[1..],
        [("message", "a job ended"), ("message", "a reply")]
    );
}

/// At a cap of one the hold notice counts one turn, not "1 turns" (T66).
#[test]
fn the_hold_notice_at_a_cap_of_one_counts_one_turn() {
    let (mut g, notices) = gate(1);
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("m2"), None);
    let notice = &notices.lock().unwrap()[0];
    assert!(notice.contains(": 1 turn in a row"), "{notice}");
}

#[test]
fn the_hold_notice_ends_with_the_hosts_remedy_for_the_cap() {
    let (g, notices) = gate(1);
    // The closure itself, as every `with_*` setter takes the part.
    let mut g = g.with_remedies(|limit: Limit| {
        (limit == Limit::AgentTurns(1)).then(|| "RAISE-IT".to_string())
    });
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("m2"), None);
    assert!(notices.lock().unwrap()[0].ends_with(" RAISE-IT"));
}

/// T177 bug 1: what was held rides in ahead of the human's message, each
/// held arrival its own message under haest's note, and the human's
/// message holds only their text; the streak starts over.
#[test]
fn the_human_posting_delivers_what_was_held_and_the_streak_starts_over() {
    let (mut g, _) = gate(1);
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("held-a"), None);
    assert_eq!(g.agent_turn("held-b"), None);
    let delivered = g.human("hello");
    assert_eq!(
        parts(&delivered),
        [
            ("note", HELD_LABEL),
            ("message", "held-a"),
            ("message", "held-b"),
            ("message", "hello")
        ]
    );
    assert!(g.agent_turn("m2").is_some());
    assert_eq!(parts(&g.human("again")), [("message", "again")]);
}

/// What `human` puts ahead of the human's message, on its own: the same
/// parts; the streak starts over as `human` starts it.
#[test]
fn take_for_human_gives_what_human_puts_ahead_of_their_message() {
    let (mut g, _) = gate(1);
    let (mut whole, _) = gate(1);
    for g in [&mut g, &mut whole] {
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("held-a"), None);
    }
    let ahead = g.take_for_human().to_input();
    assert_eq!(ahead.with_message("hello"), whole.human("hello"));
    assert!(g.agent_turn("m2").is_some(), "the streak started over");
    assert!(g.take_for_human().is_empty(), "nothing held");
    assert!(g.take_for_human().to_input().is_empty());
}

/// Round 3 C2: a human's message no turn read hands back what it took:
/// held again, ahead of what was held since, and the streak as it was,
/// so the next arrival is held too and the next message carries all of
/// it under one note.
#[test]
fn what_a_message_no_turn_read_took_goes_back_as_it_was() {
    let (mut g, notices) = gate(1);
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("held-a"), None);
    let took = g.take_for_human();
    g.give_back(took);
    assert_eq!(g.held(), 1);
    assert_eq!(g.agent_turn("held-b"), None, "the streak is back");
    assert_eq!(notices.lock().unwrap().len(), 1, "one notice per hold");
    assert_eq!(
        parts(&g.human("hello")),
        [
            ("note", HELD_LABEL),
            ("message", "held-a"),
            ("message", "held-b"),
            ("message", "hello")
        ]
    );
}

/// A cap of 0 is no cap (the `claude` profile's `max_agent_turns`, T147):
/// every turn runs as it came, with no nudge, and nothing is held or said.
#[test]
fn cap_zero_never_holds() {
    let (mut g, notices) = gate(0);
    for i in 0..100 {
        let m = format!("m{i}");
        assert_eq!(g.agent_turn(&m), Some(TurnInput::from(&m)));
    }
    assert!(notices.lock().unwrap().is_empty());
}

/// Round 4 N5: the turns counted after a human's message took the streak
/// add to it when the message comes back unread: no human message came
/// between any of them. Set back to what was taken instead, the gate
/// would let a turn past the cap.
#[test]
fn turns_counted_meanwhile_add_to_the_streak_given_back() {
    let (mut g, _) = gate(4);
    for m in ["m1", "m2", "m3"] {
        assert!(g.agent_turn(m).is_some());
    }
    let took = g.take_for_human();
    assert!(
        g.agent_turn("meanwhile").is_some(),
        "the streak started over"
    );
    g.give_back(took);
    assert_eq!(g.agent_turn("m5"), None, "3 + 1 turns in a row: held");
}

/// A cap raised or lifted while turns are held: the next one runs with them
/// ahead of it, once, in order; the streak goes on, so a cap back in force
/// holds at once.
#[test]
fn what_a_lifted_cap_held_runs_ahead_of_the_next_turn() {
    let (mut g, notices) = gate(1);
    assert!(g.agent_turn("m1").is_some());
    assert_eq!(g.agent_turn("m2"), None);
    assert_eq!(g.agent_turn("m3"), None);
    g.set_cap(0);
    assert_eq!(g.held(), 2, "nothing runs until the next turn");
    let input = g.agent_turn("m4").unwrap();
    let said: Vec<&str> = input.parts().iter().map(InputPart::text).collect();
    assert_eq!(said, ["m2", "m3", "m4"]);
    assert_eq!(g.held(), 0);
    assert_eq!(g.agent_turn("m5"), Some(TurnInput::from("m5")), "once");
    g.set_cap(1);
    assert_eq!(g.agent_turn("m6"), None);
    assert_eq!(notices.lock().unwrap().len(), 2, "said again: a new hold");
}
