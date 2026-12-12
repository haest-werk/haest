//! What the Agent tool's description and the subagent note say of each
//! subagent's caps and its waiting, with guidance on (T81 review B3, B4, T1).

use std::{sync::Arc, time::Duration};

use haest_core::caps::{SubagentCaps, WakeAfter};

use super::options::Recording;
use crate::agents::{
    AgentRef, AgentToolOptions, MemberCaps, MemberStart, SpawnInput, agent_tools, run::caps_said,
    subagent_note,
};

/// The Agent tool `me` gets under `opts`, with guidance on.
fn described(me: AgentRef, opts: AgentToolOptions) -> String {
    let opts = opts.with_guidance(true);
    let tools = agent_tools(Arc::new(Recording::default()), me, opts);
    let agent = tools.into_iter().find(|t| t.name() == "Agent").unwrap();
    agent.description()
}

fn capped(usd: f64, steps: u32, minutes: u64, resumes: u32) -> AgentToolOptions {
    AgentToolOptions {
        caps: Some(SubagentCaps {
            usd,
            steps,
            time: Duration::from_secs(minutes * 60),
            resumes,
            ..SubagentCaps::default()
        }),
        reopen: resumes > 0,
        ..AgentToolOptions::default()
    }
}

fn sub() -> AgentRef {
    AgentRef {
        name: "helper".into(),
        depth: 1,
    }
}

#[test]
fn the_description_follows_the_caps_and_the_resumes() {
    let main = |opts| described(AgentRef::main(), opts);
    let five = main(capped(5.0, 50, 15, 0));
    assert_ne!(five, main(capped(1.0, 50, 15, 0)));
    assert_ne!(five, main(AgentToolOptions::default()));
    assert_ne!(five, main(capped(5.0, 50, 15, 2)));
    assert_ne!(main(capped(5.0, 50, 15, 1)), main(capped(5.0, 50, 15, 2)));
}

/// The model is told of `wake_up` only while the check is on (T148): with
/// `subagent_wake_minutes = 0` the Agent description and SendMessage's
/// parameters read as without it. Unset (T154), the check is on and the
/// threshold each subagent's own: taught, in other words than a set one.
#[test]
fn wake_up_is_taught_only_while_the_check_is_on() {
    let with = |wake_after| AgentToolOptions {
        caps: Some(SubagentCaps {
            wake_after,
            ..SubagentCaps::default()
        }),
        reopen: true,
        ..AgentToolOptions::default()
    };
    let main = |opts| described(AgentRef::main(), opts);
    let (on, off) = (
        with(WakeAfter::After(Duration::from_secs(270))),
        with(WakeAfter::Never),
    );
    let derived = with(WakeAfter::FollowsCache);
    assert_ne!(main(on.clone()), main(off.clone()));
    assert_ne!(
        main(on.clone()),
        main(with(WakeAfter::After(Duration::from_secs(600))))
    );
    assert_ne!(main(derived.clone()), main(off.clone()));
    assert_ne!(main(derived.clone()), main(on.clone()));
    let send = |opts: AgentToolOptions| {
        let tools = agent_tools(Arc::new(Recording::default()), AgentRef::main(), opts);
        let send = tools
            .into_iter()
            .find(|t| t.name() == "SendMessage")
            .unwrap();
        send.parameters()["properties"].get("wake_up").is_some()
    };
    assert!(send(on));
    assert!(send(derived));
    assert!(!send(off));
}

/// Unset, the thresholds read as a person says them: "4 minutes 30
/// seconds", "59 minutes 30 seconds", not a count of seconds (T154
/// re-review NC6).
#[test]
fn the_derived_thresholds_read_in_minutes_and_seconds() {
    let opts = AgentToolOptions {
        caps: Some(SubagentCaps::default()),
        reopen: true,
        ..AgentToolOptions::default()
    };
    let said = described(AgentRef::main(), opts);
    assert!(
        said.contains("4 minutes 30 seconds on a five-minute cache"),
        "{said}"
    );
    assert!(
        said.contains("59 minutes 30 seconds on an hour's"),
        "{said}"
    );
}

/// A cap of 0 is no cap: caps all 0 say what no caps say, and one cap on
/// says only that one.
#[test]
fn a_cap_of_zero_is_said_as_no_cap() {
    let main = |opts| described(AgentRef::main(), opts);
    let none = main(AgentToolOptions::default());
    assert_eq!(main(capped(0.0, 0, 0, 0)), none);
    // A subagent that ended is resumed whatever its caps were (T144), and
    // the model is told how often even when no cap is on (review F4).
    assert_ne!(main(capped(0.0, 0, 0, 3)), none);
    assert_ne!(main(capped(0.0, 0, 0, 3)), main(capped(0.0, 0, 0, 2)));
    assert_ne!(main(capped(0.0, 0, 15, 0)), none);
    assert_ne!(main(capped(0.0, 0, 15, 0)), main(capped(5.0, 0, 15, 0)));
}

/// A subagent's background child answers into its starter only while the
/// starter runs: the subagent is not told it may end its turn meanwhile, as
/// main is.
#[test]
fn a_subagent_reads_otherwise_than_main_of_waiting() {
    let opts = AgentToolOptions::default;
    assert_ne!(
        described(AgentRef::main(), opts()),
        described(sub(), opts())
    );
}

fn note(usd: f64, steps: u32, time: Duration) -> String {
    subagent_note(&MemberStart {
        name: "helper".into(),
        id: "haest-helper-1".into(),
        parent: "main".into(),
        depth: 1,
        input: SpawnInput {
            description: "look".into(),
            ..SpawnInput::default()
        },
        model_spec: "scripted:m".into(),
        caps: MemberCaps::new(usd, steps, time),
    })
}

/// The note says each cap that is on, and nothing of one that is off: a
/// "$0" or "0 model calls" would read as a run that may not start.
#[test]
fn the_note_names_no_cap_that_is_off() {
    let fifteen = Duration::from_secs(900);
    let said = caps_said(5.0, 50, fifteen);
    assert_eq!(said.len(), 3);
    assert!(caps_said(0.0, 0, Duration::ZERO).is_empty());
    assert_eq!(caps_said(0.0, 0, fifteen), [said[2].clone()]);
    let (all, off) = (note(5.0, 50, fifteen), note(0.0, 0, Duration::ZERO));
    let time_only = note(0.0, 0, fifteen);
    for (i, cap) in said.iter().enumerate() {
        assert!(all.contains(cap.as_str()), "{all}");
        assert_eq!(time_only.contains(cap.as_str()), i == 2, "{time_only}");
    }
    // No number at all where every cap is off (the fixture has none of its
    // own), so no "$0" or "0 model calls" (review V25).
    assert!(!off.chars().any(|c| c.is_ascii_digit()), "{off}");
}
