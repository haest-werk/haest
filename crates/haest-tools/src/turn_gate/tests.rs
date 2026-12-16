use std::sync::{Arc, Mutex};

use super::*;

// Two agents answering each other start turns forever; the gate is what ends that.
fn gate(cap: u32) -> (AgentTurnGate, Arc<Mutex<Vec<String>>>) {
    let notices = Arc::new(Mutex::new(Vec::new()));
    let into = notices.clone();
    let g = AgentTurnGate::new(cap, move |n| into.lock().unwrap().push(n.to_string()));
    (g, notices)
}

#[test]
fn agent_turns_run_carry_a_nudge_from_half_the_cap_and_are_held_at_the_cap() {
    let (mut g, notices) = gate(4);
    assert_eq!(g.agent_turn("m1").as_deref(), Some("m1"));
    let nudged = g.agent_turn("m2").unwrap();
    assert!(nudged != "m2" && nudged.ends_with("m2"));
    assert!(nudged.contains("This is turn 2 in a row"), "{nudged}");
    assert!(nudged.contains("At 4 haest holds"), "{nudged}");
    assert!(g.agent_turn("m3").is_some());
    assert!(g.agent_turn("m4").is_some());
    assert_eq!(g.agent_turn("m5"), None);
    assert_eq!(g.agent_turn("m6"), None);
    assert_eq!(notices.lock().unwrap().len(), 1);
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

#[test]
fn the_human_posting_delivers_what_was_held_and_the_streak_starts_over() {
    let (mut g, _) = gate(1);
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("held-a"), None);
    assert_eq!(g.agent_turn("held-b"), None);
    let delivered = g.human("hello");
    for part in ["held-a", "held-b", "hello"] {
        assert!(delivered.contains(part));
    }
    assert!(g.agent_turn("m2").is_some());
    assert_eq!(g.human("again"), "again");
}

/// What `human` puts ahead of the text, on its own: the same message
/// once the text follows, a blank line between; the streak starts over
/// as `human` starts it.
#[test]
fn what_rides_ahead_of_the_human_is_humans_message_in_parts() {
    let (mut g, _) = gate(1);
    let (mut whole, _) = gate(1);
    for g in [&mut g, &mut whole] {
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("held-a"), None);
    }
    let held = g.take_for_human();
    let ahead = held.ahead_of_human().expect("held-a rides ahead");
    assert_eq!(format!("{ahead}\n\nhello"), whole.human("hello"));
    assert!(g.agent_turn("m2").is_some(), "the streak started over");
    assert!(g.take_for_human().is_empty(), "nothing held");
}

/// Round 3 C2: a human's message no turn read hands back what it took:
/// held again, ahead of what was held since, and the streak as it was,
/// so the next arrival is held too and the next message carries all of
/// it under one label.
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
    let delivered = g.human("hello");
    let label = "haest held until the human posted";
    assert_eq!(delivered.matches(label).count(), 1, "{delivered}");
    let at = |t| delivered.find(t).unwrap();
    assert!(at("held-a") < at("held-b") && at("held-b") < at("hello"));
}

/// What was held, on its own, for a host that passes the human's text
/// on as it is: the streak starts over as `human` starts it.
#[test]
fn taking_what_was_held_ends_the_streak_and_leaves_nothing_held() {
    let (mut g, _) = gate(1);
    assert_eq!(g.take_held(), None);
    g.agent_turn("m1");
    assert_eq!(g.agent_turn("held-a"), None);
    let held = g.take_held().unwrap();
    assert!(held.ends_with("\n\nheld-a"), "{held}");
    assert!(!held.contains("human's message"), "{held}");
    assert_eq!(g.take_held(), None);
    assert!(g.agent_turn("m2").is_some());
}

/// A cap of 0 is no cap (the `claude` profile's `max_agent_turns`, T147):
/// every turn runs as it came, with no nudge, and nothing is held or said.
#[test]
fn cap_zero_never_holds() {
    let (mut g, notices) = gate(0);
    for i in 0..100 {
        let m = format!("m{i}");
        assert_eq!(g.agent_turn(&m), Some(m.clone()));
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
