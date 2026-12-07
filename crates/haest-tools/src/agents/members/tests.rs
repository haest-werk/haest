use std::collections::HashSet;

use super::{super::SpawnInput, *};

fn named(name: &str) -> SpawnInput {
    SpawnInput {
        description: "work".into(),
        prompt: String::new(),
        name: Some(name.into()),
        model_spec: None,
        background: true,
        subagent_type: None,
        budget: None,
        schema: None,
    }
}

fn reserve(members: &mut Members, name: &str) -> String {
    let caps = SubagentCaps {
        max_concurrent: 16,
        ..SubagentCaps::default()
    };
    let m = members.reserve(&AgentRef::main(), &named(name), &caps, "r");
    m.unwrap().me.name.clone()
}

#[test]
fn a_name_is_unique_even_when_the_suffix_it_would_get_was_asked_for() {
    let mut members = Members::default();
    // seq 1, 2, 3: the third "x" would become "x-3", which the first holds.
    let names: Vec<_> = ["x-3", "x", "x", "x-4", "x"]
        .map(|n| reserve(&mut members, n))
        .into();
    let unique: HashSet<_> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "{names:?}");
    // A finished agent's name stays taken too.
    members.leave("x-3");
    let again = reserve(&mut members, "x-3");
    assert!(!names.contains(&again), "{again} reused");
    // Each name reaches its own member: leaving one leaves exactly it.
    let live = |m: &Members| m.live.iter().map(|m| m.me.name.clone()).collect::<Vec<_>>();
    let before = live(&members);
    members.leave(&names[1]);
    assert_eq!(live(&members).len(), before.len() - 1);
    assert!(!live(&members).contains(&names[1]));
}

/// A member that ran before a restart and is refused when it comes back
/// keeps its name taken: a newcomer never gets it (or its run key).
#[test]
fn a_member_refused_when_it_comes_back_keeps_its_name_taken() {
    let mut members = Members::default();
    members.remember("scout-1");
    members.restore("scout-1", 1, "r", None).unwrap();
    members.forget("scout-1");
    assert!(members.known("scout-1"), "its name is free again");
    assert_ne!(reserve(&mut members, "scout-1"), "scout-1");
}

/// A member StopAgent stopped runs until its turn ends (a tool that
/// ignores its cancel keeps it going), but it no longer counted toward
/// `max_concurrent`: one more started beside it.
#[test]
fn a_stopped_member_still_winding_down_counts_toward_max_concurrent() {
    let caps = SubagentCaps {
        max_concurrent: 1,
        ..SubagentCaps::default()
    };
    let mut members = Members::default();
    let first = members.reserve(&AgentRef::main(), &named("a"), &caps, "r");
    let first = first.unwrap().me.name.clone();
    members.get_mut(&first).unwrap().status = Status::Stopped;

    let second = members.reserve(&AgentRef::main(), &named("b"), &caps, "r");

    assert!(
        matches!(second, Err(AgentError::TooMany { running: 1, max: 1 })),
        "a second agent started while the stopped one still ran"
    );
    members.leave(&first);
    assert!(
        members
            .reserve(&AgentRef::main(), &named("b"), &caps, "r")
            .is_ok()
    );
}
