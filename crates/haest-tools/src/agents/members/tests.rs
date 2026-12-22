use std::{collections::HashSet, sync::Arc, time::Duration};

use haest_core::{
    Agent, AgentDeps, AgentOptions, ClockRef, SharedDeps, ShutWorkspace, Tools, caps::WakeAfter,
    testing::ScriptedProvider,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::{super::SpawnInput, *};

/// Now, on a host clock that does not move.
fn moment() -> Moment {
    Moment::now(&ClockRef::new(|| 1_000_000_u64))
}

fn named(name: &str) -> SpawnInput {
    SpawnInput {
        description: "work".into(),
        prompt: String::new(),
        name: Some(name.into()),
        model_spec: None,
        background: true,
        subagent_type: None,
        omit_context: None,
        isolation: None,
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
    members.leave("x-3", false);
    let again = reserve(&mut members, "x-3");
    assert!(!names.contains(&again), "{again} reused");
    // Each name reaches its own member: leaving one leaves exactly it.
    let live = |m: &Members| m.live.iter().map(|m| m.me.name.clone()).collect::<Vec<_>>();
    let before = live(&members);
    members.leave(&names[1], false);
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
    members.leave(&first, false);
    assert!(
        members
            .reserve(&AgentRef::main(), &named("b"), &caps, "r")
            .is_ok()
    );
}

/// An agent that never ran: what a member kept in memory holds.
fn idle_agent() -> KeptAgent {
    let models = ScriptedProvider::new([]).resolver();
    let deps = AgentDeps::new(
        SharedDeps::new(models, "/", ShutWorkspace),
        Tools::new(),
        "",
    );
    Arc::new(Mutex::new(Agent::new(
        deps,
        AgentOptions::new("scripted:m"),
    )))
}

/// A member that answered, kept with an empty history.
fn kept(name: &str) -> Kept {
    Kept {
        persisted: false,
        me: AgentRef {
            name: name.into(),
            depth: 1,
        },
        description: "work".into(),
        subagent_type: None,
        omit_context: false,
        cwd: None,
        model_spec: "fake:m".into(),
        agent: Some(idle_agent()),
        last_turn: String::new(),
        ended: Some(moment()),
        cache_used: Some(moment()),
        cache: HistoryCache::For(Duration::from_secs(300)),
        history_tokens: 0,
        reopened: 0,
        pending: Vec::new(),
        tick: None,
    }
}

/// A member a restart brought back: its card, its history on disk.
fn card(name: &str) -> Kept {
    Kept {
        agent: None,
        persisted: true,
        ended: None,
        cache_used: None,
        cache: HistoryCache::Unknown,
        ..kept(name)
    }
}

/// At most [`kept::KEPT_MAX`] members are kept: one more pushes out the
/// oldest, whose name stays taken, so a message to it is refused as let go
/// (not as finished: it was resumable); the rest are still kept.
#[test]
fn at_most_kept_max_members_are_kept_the_oldest_leaving_first() {
    let caps = SubagentCaps {
        max_concurrent: 16,
        resumes: 1,
        ..SubagentCaps::default()
    };
    let mut members = Members::default();
    let names: Vec<String> = (0..=kept::KEPT_MAX).map(|i| format!("m{i}")).collect();
    for name in &names {
        let name = reserve(&mut members, name);
        members.leave(&name, false);
        assert_eq!(members.keep(kept(&name), 1), 1);
    }
    let mut take = |name: &str| {
        let taken = members.take_kept(name, &caps, "r", true, None, || Ok(None));
        taken.map(|t| t.is_some())
    };
    let let_go = AgentError::LetGo {
        name: names[0].clone(),
        max: kept::KEPT_MAX,
    };
    assert_eq!(take(&names[0]), Err(let_go), "the oldest left");
    assert_eq!(take(&names[1]), Ok(true));
    assert!(members.known(&names[0]), "its name stays taken");
}

/// One pushed out of memory to disk by newer ones leaves its agent behind,
/// so nothing keeps its cache warm any more (T154); the newer ones keep
/// theirs.
#[test]
fn a_member_pushed_out_of_memory_has_no_agent_to_keep_warm() {
    let mut members = Members::default();
    let names: Vec<String> = (0..=kept::KEPT_MAX).map(|i| format!("m{i}")).collect();
    for name in &names {
        let name = reserve(&mut members, name);
        members.leave(&name, false);
        let on_disk = Kept {
            persisted: true,
            tick: Some(CancellationToken::new()),
            ..kept(&name)
        };
        assert_eq!(members.keep(on_disk, 1), 1);
    }
    let of = |name: &str| {
        let kept = members.kept.iter().find(|k| k.me.name == name);
        kept.map(|k| (k.agent.is_some(), k.tick.is_some()))
    };
    assert_eq!(of(&names[0]), Some((false, false)), "on disk only, no tick");
    assert_eq!(of(&names[1]), Some((true, true)));
}

/// The tick running on a member's agent stops when the agent is let go:
/// pushed out of memory, or by a fresh conversation (T154 review C5).
#[test]
fn a_member_let_go_stops_the_tick_on_its_agent() {
    let mut members = Members::default();
    let ticks: Vec<CancellationToken> = (0..=kept::KEPT_MAX)
        .map(|i| {
            let name = reserve(&mut members, &format!("m{i}"));
            members.leave(&name, false);
            let tick = CancellationToken::new();
            let ticking = Kept {
                tick: Some(tick.clone()),
                ..kept(&name)
            };
            members.keep(ticking, 1);
            tick
        })
        .collect();
    assert!(ticks[0].is_cancelled(), "pushed out of memory");
    assert!(!ticks[1].is_cancelled());
    members.clear_kept();
    assert!(ticks.iter().all(CancellationToken::is_cancelled), "cleared");
}

/// A member's durable run is its one owner while it runs again: the copy
/// kept from before a restart (on disk only) is dropped, so a message never
/// reopens it beside the running one.
#[test]
fn a_member_seated_again_by_its_durable_run_is_no_longer_kept() {
    let mut members = Members::default();
    assert!(members.restore_kept(card("scout"), 2));
    assert_eq!(members.reopened_of("scout"), Some(0));
    members.restore("scout", 1, "r", None).unwrap();
    assert_eq!(members.reopened_of("scout"), None);
}

/// A member a restart brings back that was reopened as often as one may be
/// is not kept: a message to it says so.
#[test]
fn a_restored_member_reopened_as_often_as_allowed_is_used_up() {
    let caps = SubagentCaps {
        resumes: 2,
        ..SubagentCaps::default()
    };
    let mut members = Members::default();
    let used = Kept {
        reopened: 2,
        ..card("scout")
    };
    assert!(!members.restore_kept(used, 2));
    let taken = members.take_kept("scout", &caps, "r", true, None, || Ok(None));
    assert!(matches!(taken, Err(AgentError::ResumesUsedUp { .. })));
}

/// A member a restart brought back has no idle time anyone knows: it counts
/// as cold, so a message that does not wake it is refused, and one that does
/// resumes it (T148).
#[test]
fn a_restored_member_is_cold_and_needs_the_flag() {
    let caps = SubagentCaps::default();
    let mut members = Members::default();
    assert!(members.restore_kept(card("scout"), caps.resumes));
    let now = Some(moment());
    let taken = members.take_kept("scout", &caps, "r", true, now, || Ok(None));
    assert!(
        matches!(taken, Err(AgentError::NeedsWakeUp { idle: None, .. })),
        "refused unwoken"
    );
    let taken = members.take_kept("scout", &caps, "r", true, None, || Ok(None));
    assert!(matches!(taken, Ok(Some(_))), "woken");
}

/// A wake-up threshold of zero is the check turned off, as
/// `subagent_wake_minutes = 0` reads: a cold member is resumed unwoken
/// (T154 re-review NC2).
#[test]
fn a_zero_threshold_never_asks_for_the_flag() {
    let caps = SubagentCaps {
        wake_after: WakeAfter::After(Duration::ZERO),
        ..SubagentCaps::default()
    };
    let mut members = Members::default();
    assert!(members.restore_kept(card("scout"), caps.resumes));
    let now = Some(moment());
    let taken = members.take_kept("scout", &caps, "r", true, now, || Ok(None));
    assert!(matches!(taken, Ok(Some(_))), "not asked");
}

/// What a kept member writes to disk says whether it left the instruction
/// files out (T157): the meta a kept-warm member is written with too.
#[test]
fn a_kept_members_meta_carries_its_choice() {
    let omitting = Kept {
        omit_context: true,
        ..kept("scout")
    };
    assert!(omitting.meta().omit_context);
    assert!(!kept("scout").meta().omit_context);
}
