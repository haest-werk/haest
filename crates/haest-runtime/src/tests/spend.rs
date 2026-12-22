//! `/budget` and its other name `/spend`: the conversation's and each turn's
//! caps, changed to last or for a while, as the loop reads them.

use std::{sync::Arc, time::Duration};

use haest_core::{
    InputPart,
    caps::{ConversationCaps, SubagentBudgets, TurnCaps},
    fs::MemFs,
    testing::FakeWallClock,
};
use haest_tools::AgentRef;
use tokio_util::sync::CancellationToken;

use super::{hardcoded, keyed, keyed_with};
use crate::{BuildOptions, Resume, Runtime, Slash, testkit::Recorded};

const T0: u64 = 1_800_000_000_000;
const MINUTE: u64 = 60_000;

/// Every cap in force, as the ledger and the loop read them.
fn caps(rt: &Runtime<Recorded>) -> (ConversationCaps, TurnCaps) {
    let shared = rt.agent().deps().shared();
    let turn = shared.turn_caps().turn_caps(rt.agent().model_spec());
    (shared.ledger().unwrap().caps(), turn.unwrap())
}

async fn run(rt: &mut Runtime<Recorded>, line: &str) {
    let outcome = rt.slash(line, &CancellationToken::new()).await;
    assert_eq!(outcome, Slash::Done, "{line}");
}

async fn runtime() -> Runtime<Recorded> {
    let mut rt = keyed(&Arc::new(MemFs::new()), Resume::New).await;
    run(&mut rt, "/spend 10 tokens 1000 turn 2 steps 7").await;
    rt
}

#[tokio::test]
async fn caps_combine_in_one_line_and_0_removes_one() {
    let mut rt = runtime().await;
    let (conversation, turn) = caps(&rt);
    assert_eq!(conversation.max_usd, 10.0);
    assert_eq!(conversation.max_unpriced_tokens, 1000);
    assert_eq!((turn.max_turn_usd, turn.max_turn_steps), (2.0, 7));

    run(&mut rt, "/budget turn 0").await;
    let (same, turn) = caps(&rt);
    assert_eq!(same, conversation);
    assert_eq!((turn.max_turn_usd, turn.max_turn_steps), (0.0, 7));
}

#[tokio::test]
async fn a_change_for_a_while_ends_at_its_moment() {
    let wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    let before = caps(&rt);
    run(&mut rt, "/spend 40 turn 5 for 2h").await;
    wall.set(T0 + 120 * MINUTE - 1);
    let (conversation, turn) = caps(&rt);
    assert_eq!((conversation.max_usd, turn.max_turn_usd), (40.0, 5.0));
    assert_eq!(turn.max_turn_steps, 7, "not named, not changed");
    wall.set(T0 + 120 * MINUTE);
    assert_eq!(caps(&rt), before);

    run(&mut rt, "/spend steps 9 today").await;
    assert_eq!(caps(&rt).1.max_turn_steps, 9);
    wall.set(wall_day_later());
    assert_eq!(caps(&rt), before);
}

/// Past any local midnight that follows the test's start.
fn wall_day_later() -> u64 {
    T0 + 28 * 60 * MINUTE
}

#[tokio::test]
async fn off_lifts_every_spending_cap_until_its_moment() {
    let wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    let before = caps(&rt);
    for (line, minutes) in [("/spend off", 60), ("/budget off 30m", 30)] {
        wall.set(T0);
        run(&mut rt, line).await;
        wall.set(T0 + minutes * MINUTE - 1);
        let (conversation, turn) = caps(&rt);
        assert_eq!(conversation.max_usd, 0.0, "{line}");
        assert_eq!(conversation.max_unpriced_tokens, 0, "{line}");
        let lifted = TurnCaps {
            max_turn_usd: 0.0,
            max_turn_tokens: 0,
            max_turn_steps: 0,
            max_turn_time: Duration::ZERO,
            ..before.1.clone()
        };
        assert_eq!(turn, lifted, "{line}: the other guards stay");
        wall.set(T0 + minutes * MINUTE);
        assert_eq!(caps(&rt), before, "{line}");
    }
}

#[tokio::test]
async fn on_ends_what_was_for_a_while_and_nothing_else() {
    let _wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    let before = caps(&rt);
    for line in ["/spend off today", "/spend 3 steps 1 for 5m"] {
        run(&mut rt, line).await;
        assert_ne!(caps(&rt), before, "{line}");
        run(&mut rt, "/spend on").await;
        assert_eq!(caps(&rt), before, "{line}");
    }
    run(&mut rt, "/spend on").await;
    assert_eq!(caps(&rt), before, "nothing to end");
}

/// A cap set to last while all are off is in force at once; the rest stay off.
#[tokio::test]
async fn a_lasting_cap_during_off_holds_at_once() {
    let wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    run(&mut rt, "/spend off").await;
    run(&mut rt, "/spend 15 turn 4").await;
    let (conversation, turn) = caps(&rt);
    assert_eq!((conversation.max_usd, turn.max_turn_usd), (15.0, 4.0));
    assert_eq!(turn.max_turn_steps, 0, "still off");
    wall.set(T0 + 60 * MINUTE);
    let (conversation, turn) = caps(&rt);
    assert_eq!((conversation.max_usd, turn.max_turn_usd), (15.0, 4.0));
    assert_eq!(turn.max_turn_steps, 7);
}

/// /clear keeps the spend and its caps, one for a while included: it still
/// ends at its own moment.
#[tokio::test]
async fn clear_keeps_the_caps_and_when_they_end() {
    let wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    let before = caps(&rt);
    run(&mut rt, "/spend off").await;
    let off = caps(&rt);
    run(&mut rt, "/clear").await;
    assert_eq!(caps(&rt), off);
    wall.set(T0 + 60 * MINUTE);
    assert_eq!(caps(&rt), before);
}

#[tokio::test]
async fn a_line_it_cannot_read_whole_changes_nothing() {
    let _wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    let before = caps(&rt);
    for args in [
        "40 turn",
        "40 turn x",
        "40 50",
        "40 for",
        "40 for 2d",
        "40 for 169h",
        "off 10081m",
        "1e-400",
        "turn 0.1e-999",
        "40 for 0m",
        "40 for 2h steps 3",
        "40 for 99999999999999999999h",
        "for 2h",
        "today",
        "steps 1.5",
        "steps 5000000000",
        "turn -1",
        "inf",
        "off 0h",
        "off 5",
        "off 30m 40",
        "off for ever",
        "on 40",
        "status 40",
        "lots",
    ] {
        let errors = rt.ui().warnings().len();
        run(&mut rt, &format!("/spend {args}")).await;
        assert_eq!(caps(&rt), before, "/spend {args}");
        assert!(rt.ui().warnings().len() > errors, "/spend {args} said why");
    }
}

/// Bare or `status`: said, and nothing changed.
#[tokio::test]
async fn status_says_the_caps_and_changes_none() {
    let _wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    run(&mut rt, "/spend turn 123 steps 456 agent-turns 789 for 5m").await;
    let before = caps(&rt);
    for line in ["/spend", "/budget status"] {
        run(&mut rt, line).await;
        let said = rt.ui().infos().last().cloned().unwrap();
        for cap in ["$10", "1000", "$123", "456", "789"] {
            assert!(said.contains(cap), "{line} says {cap}: {said}");
        }
        assert_eq!(caps(&rt), before, "{line}");
    }
}

/// What the hub caps the next subagent's spend at when its spawn names no
/// budget, as the Agent tool's `budget` parameter says it.
fn next_agents_cap(rt: &Runtime<Recorded>) -> String {
    let tools = rt.subagents().tools_for(&AgentRef::main());
    let agent = tools.iter().find(|t| t.name() == "Agent").unwrap();
    let budget = &agent.parameters()["properties"]["budget"]["description"];
    let said = budget.as_str().expect("a budget parameter");
    let usd = said.split_once("usd ").unwrap().1;
    usd.split_once(';').unwrap().0.to_owned()
}

#[tokio::test]
async fn a_subagents_spend_cap_is_the_humans_from_the_next_one_on() {
    let wall = FakeWallClock::install(T0);
    let mut settings = hardcoded();
    settings.subagents.budgets = SubagentBudgets::Capped;
    let fs = Arc::new(MemFs::new());
    let mut rt = keyed_with(&fs, settings, BuildOptions::default()).await;
    let capped = |rt: &Runtime<Recorded>, usd: &str| {
        let said = next_agents_cap(rt);
        assert!(said.contains(&format!("at most {usd} ")), "{usd}: {said}");
    };
    run(&mut rt, "/spend agent 3").await;
    capped(&rt, "$3");
    run(&mut rt, "/spend agent 6 for 5m").await;
    capped(&rt, "$6");
    run(&mut rt, "/spend off 5m").await;
    assert!(!next_agents_cap(&rt).contains('$'), "lifted");
    wall.set(T0 + 5 * MINUTE);
    capped(&rt, "$3");
    run(&mut rt, "/spend agent 4 agent 5").await;
    capped(&rt, "$3");
}

#[tokio::test]
async fn a_change_for_a_while_says_when_it_replaces_one() {
    let wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    for (line, replaces) in [
        ("/spend turn 5 for 168h", false),
        ("/spend 0e5 for 5m", true),
        ("/spend off 5m", true),
        ("/spend on", false),
        ("/spend off 5m", false),
    ] {
        run(&mut rt, line).await;
        let said = rt.ui().infos().last().cloned().unwrap();
        assert_eq!(
            said.contains(crate::spend::REPLACED),
            replaces,
            "{line}: {said}"
        );
    }
    wall.set(T0 + 5 * MINUTE);
    run(&mut rt, "/spend off 5m").await;
    let said = rt.ui().infos().last().cloned().unwrap();
    assert!(
        !said.contains(crate::spend::REPLACED),
        "it had ended: {said}"
    );
}

/// Under `main` the model may pass the setting's cap, never the human's.
#[tokio::test]
async fn the_humans_subagent_cap_is_a_ceiling_under_main_too() {
    let mut settings = hardcoded();
    settings.subagents.budgets = SubagentBudgets::Main;
    let fs = Arc::new(MemFs::new());
    let mut rt = keyed_with(&fs, settings, BuildOptions::default()).await;
    assert!(next_agents_cap(&rt).starts_with("any amount"));
    run(&mut rt, "/spend agent 3").await;
    let said = next_agents_cap(&rt);
    assert!(said.starts_with("at most $3 "), "{said}");
}

/// An agent starts a turn: whether it runs, not held.
fn agent_turn(rt: &mut Runtime<Recorded>) -> bool {
    rt.inbox_mut().agent_turn("ping").is_some()
}

#[tokio::test]
async fn the_turns_agents_start_in_a_row_are_capped_as_the_human_says() {
    let wall = FakeWallClock::install(T0);
    let mut settings = hardcoded();
    settings.max_agent_turns = 2;
    let fs = Arc::new(MemFs::new());
    let mut rt = keyed_with(&fs, settings, BuildOptions::default()).await;
    // After a message from the human, how many run before one is held.
    let run_in_a_row = |rt: &mut Runtime<Recorded>| {
        let _ = rt.inbox_mut().human("go on");
        (0..9).take_while(|_| agent_turn(rt)).count()
    };
    assert_eq!(run_in_a_row(&mut rt), 2, "the setting's");
    run(&mut rt, "/spend agent-turns 3").await;
    assert_eq!(run_in_a_row(&mut rt), 3);
    for bad in ["1.5", "4 agent-turns 5", "x", ""] {
        run(&mut rt, &format!("/spend agent-turns {bad}")).await;
        assert_eq!(run_in_a_row(&mut rt), 3, "{bad:?} changes nothing");
    }
    run(&mut rt, "/spend agent-turns 5 for 5m").await;
    assert_eq!(run_in_a_row(&mut rt), 5);
    run(&mut rt, "/spend on").await;
    assert_eq!(run_in_a_row(&mut rt), 3);
    run(&mut rt, "/spend off 5m").await;
    assert_eq!(run_in_a_row(&mut rt), 9, "lifted");
    wall.set(T0 + 5 * MINUTE);
    assert_eq!(run_in_a_row(&mut rt), 3, "it ended by itself");
    run(&mut rt, "/spend agent-turns 0").await;
    assert_eq!(run_in_a_row(&mut rt), 9, "0 removes it");
}

/// Lifted with turns held: the next one carries them; no message from the
/// human is needed.
#[tokio::test]
async fn a_lift_lets_the_held_turns_go_with_the_next() {
    let _wall = FakeWallClock::install(T0);
    let mut rt = runtime().await;
    run(&mut rt, "/spend agent-turns 1").await;
    assert!(agent_turn(&mut rt));
    assert!(!agent_turn(&mut rt));
    assert_eq!(rt.inbox().held(), 1);
    run(&mut rt, "/spend off").await;
    let input = rt.inbox_mut().agent_turn("pong").unwrap();
    let said: Vec<&str> = input.parts().iter().map(InputPart::text).collect();
    assert_eq!(said, ["ping", "pong"]);
    assert_eq!(rt.inbox().held(), 0);
}
