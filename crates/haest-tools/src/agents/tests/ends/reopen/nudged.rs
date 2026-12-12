//! T142 x T144: a resumed member that was nudged hands back its last SHOWN
//! answer, and a durable conversation's member that answered is resumed
//! outside any durable run.

use async_trait::async_trait;
use haest_core::{
    AgentHooks, Message, SharedDeps,
    catalog::ModelFacts,
    messages::Nudge,
    provider::ProviderRequest,
    run::{MemoryRunStore, RunKey},
};

use super::{
    super::super::support::{Rig, now, say},
    MSG, answers_after, reopenable, reopens_once, told,
};

struct AllNudged;

impl ModelFacts for AllNudged {
    fn nudge_text_end(&self, _spec: &str) -> bool {
        true
    }
}

struct Wakes;

#[async_trait]
impl AgentHooks for Wakes {
    fn can_wake(&self) -> bool {
        true
    }
}

/// Whether `req` follows the quiet nudge.
fn after_nudge(req: &ProviderRequest) -> bool {
    matches!(req.messages.last(), Some(Message::User(u)) if u.nudge == Some(Nudge::Quiet))
}

/// The member's reply to the nudge is hidden: its first turn and its
/// resumed turn both hand back what it said before it.
#[tokio::test(start_paused = true)]
async fn a_resumed_nudged_member_hands_back_its_shown_answer() {
    let member = now(|req, _| match (told(req, MSG), after_nudge(req)) {
        (false, false) => say("FIRST shown"),
        (false, true) => say("HIDDEN one"),
        (true, false) => say("SECOND shown"),
        (true, true) => say("HIDDEN two"),
    });
    let mut r = Rig::new(reopens_once(), member, reopenable(1));
    r.adjust(|d: SharedDeps| d.with_facts(AllNudged).with_hooks(Wakes));
    r.turn("go").await;
    let results = r.tool_results();
    assert!(results[0].0.contains("FIRST shown") && !results[0].0.contains("HIDDEN"));
    let answers = answers_after(&r, 1).await;
    assert!(
        answers.len() == 1 && answers[0].contains("SECOND shown") && !answers[0].contains("HIDDEN"),
        "{answers:?}"
    );
}

/// A durable conversation, no durable restore: a member that answered is
/// reopened outside any durable run, its answer reaching main, and the
/// reopen writes no durable run of its own.
#[tokio::test(start_paused = true)]
async fn a_durable_member_that_answered_is_reopened_in_process() {
    let store = MemoryRunStore::new();
    let member = now(|req, _| {
        if told(req, MSG) {
            say("second")
        } else {
            say("first")
        }
    });
    let mut r = Rig::new(reopens_once(), member, reopenable(1));
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    let end = r.main.run_durable(&turn, "go", &mut r.events).await;
    assert!(end.is_ok(), "{end:?}");
    let results = r.tool_results();
    assert!(!results[1].1, "{}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert!(
        answers.len() == 1 && answers[0].contains("second"),
        "{answers:?}"
    );
    assert_eq!(store.keys().len(), 2, "no durable run for the reopen");
}
