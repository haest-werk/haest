//! What `turn.end` hands a hook beyond the agent: the answer that ends the
//! turn, and whether a `turn.end` decision already kept this turn going,
//! the same for a hook inside a nested [`Mods`] built over its own
//! [`ModEnv`](crate::ModEnv).

use std::sync::Mutex;

use haest_core::{
    Agent, AgentDeps, AgentOptions, AssistantMessage, SharedDeps, catalog::ModelFacts,
    workspace::ShutWorkspace,
};

use super::*;
use crate::{ModLoopHooks, api::ModRef, decision::TurnEndDecision, payload::TurnEndPayload};

type Seen = Arc<Mutex<Vec<(String, bool)>>>;

/// The answer's text and `continued`, as a hook was handed them.
fn seen(p: &TurnEndPayload) -> (String, bool) {
    let answer: AssistantMessage =
        serde_json::from_value(p.answer.clone().expect("turn.end hands the answer")).unwrap();
    (answer.text(), p.continued)
}

/// A `turn.end` hook that writes down what it was handed and passes.
fn recorder(log: &Seen) -> HookSet {
    let log = log.clone();
    HookSet::new().on_turn_end(move |p: TurnEndPayload, _: CancellationToken| {
        log.lock().unwrap().push(seen(&p));
        async { Ok::<_, BoxError>(TurnEndDecision::default()) }
    })
}

/// A `turn.end` hook that keeps a turn going once, as a Claude Code stop
/// hook does with `stop_hook_active`: only when no decision did yet.
fn once_per_turn() -> HookSet {
    HookSet::new().on_turn_end(|p: TurnEndPayload, _: CancellationToken| async move {
        let decision = TurnEndDecision::default();
        Ok::<_, BoxError>(if p.continued {
            decision
        } else {
            decision.with_continue("check once more")
        })
    })
}

async fn two_turns(mods: &Mods) -> Agent {
    let p = ScriptedProvider::new(["first", "second", "third", "fourth"].map(text_answer));
    let mut agent = looped(&p, NoHooks, mods, Tools::new());
    for input in ["go", "again"] {
        let end = agent.run(input, &mut Vec::new()).await;
        assert_eq!(end.error, None);
    }
    assert_eq!(p.requests().len(), 4);
    agent
}

#[tokio::test]
async fn turn_end_hands_the_answer_and_whether_a_decision_already_kept_the_turn_going() {
    let log = Seen::default();
    let haest = env(TestUi::new(), WorkspaceMode::Sandbox);
    let mods = Mods::new(haest, [recorder(&log), once_per_turn()]);
    two_turns(&mods).await;
    // Each turn was kept going once; a new turn starts over.
    let expected = [
        ("first", false),
        ("second", true),
        ("third", false),
        ("fourth", true),
    ];
    assert_eq!(
        *log.lock().unwrap(),
        expected.map(|(t, c)| (t.to_string(), c))
    );
}

#[tokio::test]
async fn a_hook_in_a_nested_mods_on_its_own_env_sees_the_outer_decision() {
    let log = Seen::default();
    let inner = Mods::new(env(TestUi::new(), WorkspaceMode::Sandbox), [recorder(&log)]);
    let outer = env(TestUi::new(), WorkspaceMode::Sandbox);
    let mods = Mods::new(outer, [ModRef::new(inner), ModRef::new(once_per_turn())]);
    two_turns(&mods).await;
    let flags: Vec<bool> = log.lock().unwrap().iter().map(|(_, c)| *c).collect();
    assert_eq!(flags, [false, true, false, true]);
}

/// Every model opted into the quiet nudge.
struct AllNudged;

impl ModelFacts for AllNudged {
    fn nudge_text_end(&self, _spec: &str) -> bool {
        true
    }
}

/// The answer `turn.end` hands is the one the human was shown: past the
/// loop's quiet nudge and the reply to it it kept off screen.
#[tokio::test]
async fn turn_end_hands_the_shown_answer_past_a_quiet_reply() {
    let log = Seen::default();
    let mods = Mods::new(env(TestUi::new(), WorkspaceMode::Sandbox), [recorder(&log)]);
    let p = ScriptedProvider::new(["Here it is.", "<!-- empty -->"].map(text_answer));
    let shared = SharedDeps::new(p.resolver(), "/", ShutWorkspace).with_facts(AllNudged);
    let deps = AgentDeps::new(shared, Tools::new(), "")
        .with_hooks(ModLoopHooks::new(NoHooks, mods.clone()));
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.error, None);
    assert_eq!(p.requests().len(), 2, "the nudge went out");
    assert_eq!(*log.lock().unwrap(), [("Here it is.".to_string(), false)]);
}
