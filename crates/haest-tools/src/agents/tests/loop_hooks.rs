//! The conversation's hooks around an answer are not run on a subagent's:
//! what they do (refuse an answer, keep a turn going) was meant for the
//! conversation's own agent.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{Agent, AgentHooks, AssistantMessage, BoxError, TurnOutcome, catalog::ModelFacts};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{
    caps,
    support::{Rig, now, say, spawns},
};

/// The conversation's hooks: the answers they were asked about, and how
/// many turn ends.
#[derive(Default)]
struct Counting {
    answers: Mutex<Vec<String>>,
    turn_ends: Mutex<u32>,
}

#[async_trait]
impl AgentHooks for Counting {
    async fn after_model_call(
        &self,
        _: &mut Agent,
        answer: &AssistantMessage,
        _: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.answers.lock().unwrap().push(answer.text());
        Ok(())
    }
    async fn before_turn_end(
        &self,
        _: &mut Agent,
        _: &TurnOutcome,
        _: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        *self.turn_ends.lock().unwrap() += 1;
        Ok(None)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_conversations_hooks_around_an_answer_are_not_run_on_a_subagents() {
    let mut r = Rig::new(
        spawns(json!({"description": "looker", "prompt": "p"}), "ok"),
        now(|_, _| say("found it")),
        caps(),
    );
    let host = Arc::new(Counting::default());
    let hooks = host.clone();
    r.adjust(move |d| d.with_hooks(hooks.clone()));
    r.turn("go").await;

    assert_eq!(r.ids("started").len(), 1);
    // Main's two answers (the spawn, then "ok"); not the subagent's.
    let answers = host.answers.lock().unwrap().clone();
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert!(!answers.iter().any(|a| a == "found it"), "{answers:?}");
    assert_eq!(*host.turn_ends.lock().unwrap(), 1);
}

/// Every model opted into the quiet nudge.
struct AllNudged;

impl ModelFacts for AllNudged {
    fn nudge_text_end(&self, _spec: &str) -> bool {
        true
    }
}

/// A conversation that can still be woken (so main ends on its text).
struct Wakes;

#[async_trait]
impl AgentHooks for Wakes {
    fn can_wake(&self, _turn_started: std::time::Instant) -> bool {
        true
    }
}

/// A subagent's text reply is its answer to its parent: never nudged,
/// even on a model opted in, whatever the conversation's hooks say.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_text_reply_is_never_nudged() {
    let mut r = Rig::new(
        spawns(json!({"description": "looker", "prompt": "p"}), "ok"),
        now(|_, _| say("found it")),
        caps(),
    );
    r.adjust(|d| d.with_facts(AllNudged).with_hooks(Wakes));
    r.turn("go").await;

    assert_eq!(r.ids("started").len(), 1);
    assert_eq!(r.provider_sub_tools().len(), 1, "one subagent call");
}
