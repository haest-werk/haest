//! What lands right after a run's sole EndTurn result: steering queued by
//! then (T68), or the host's continuation from `before_turn_end`. Each
//! lands with the result, no await between, so a run stopped while its
//! media loads resumes with the end's call open, never with a result that
//! reads as an end the host let through.

use std::sync::atomic::AtomicUsize;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    deps::AgentHooks,
    error::BoxError,
    events::TurnOutcome,
    messages::{MediaPart, StopReason},
    run::{Served, replay_run},
    testing::tool_answer,
};

const STEER: &str = "one more thing";

/// A host whose media for [`STEER`] never loads the first time, so the run
/// is stopped there; it counts each `before_turn_end`.
#[derive(Default)]
struct StuckOnce {
    loading: Notify,
    stuck: AtomicBool,
    ends: AtomicUsize,
}

#[async_trait]
impl AgentHooks for StuckOnce {
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == STEER && !self.stuck.swap(true, Ordering::SeqCst) {
            self.loading.notify_one();
            std::future::pending::<()>().await;
        }
        (Vec::new(), Vec::new())
    }
    async fn before_turn_end(
        &self,
        _: &mut Agent,
        _: &TurnOutcome,
        _: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        self.ends.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}

fn end_call(id: &str) -> crate::messages::AssistantMessage {
    tool_answer(&[(id, "EndTurn", json!({"status": "complete"}))])
}

#[tokio::test]
async fn a_run_dropped_while_steering_loads_at_its_end_resumes_with_the_steering() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([end_call("first"), end_call("last")]);
    let mut agent = explicit_durable(&p, &store);
    let host = Arc::new(StuckOnce::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let control = agent.control();
    let mut steered = false;
    let mut sink = |ev: LoopEvent| {
        if !steered && matches!(ev, LoopEvent::Assistant { .. }) {
            steered = true;
            control.steer(STEER);
        }
    };
    kill_when(&host.loading, agent.run_durable(&key, "go", &mut sink)).await;

    // Nothing of the step landed: the end's call is still open.
    let run = replay_run(&store.lines(&key).join("\n")).unwrap();
    assert_eq!(run.pending.len(), 1, "{:?}", run.pending);
    assert_eq!(agent.control().queued(), 1, "the dropped step put it back");

    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(resumed.served, Served::Resumed);
    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
    assert_eq!(resumed.end_status, Some(EndTurnStatus::Complete));
    let requests = p.requests();
    assert_eq!(requests.len(), 2);
    let sent = &requests[1].messages;
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == STEER));
    assert_eq!(
        host.ends.load(Ordering::SeqCst),
        1,
        "only the real end asks"
    );
    assert_eq!(agent.control().queued(), 0);
}

const GO_ON: &str = "check the rest";

/// A host that keeps the first end going with [`GO_ON`], whose media never
/// loads: the process dies there.
#[derive(Default)]
struct DiesLoadingItsContinuation {
    loading: Notify,
}

#[async_trait]
impl AgentHooks for DiesLoadingItsContinuation {
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == GO_ON {
            self.loading.notify_one();
            std::future::pending::<()>().await;
        }
        (Vec::new(), Vec::new())
    }
    async fn before_turn_end(
        &self,
        _: &mut Agent,
        _: &TurnOutcome,
        _: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        Ok(Some(GO_ON.into()))
    }
}

/// T68 review 2, B2: a run killed while the hook's continuation loads its
/// media. Its resume must not read the end's result as an accepted end.
#[tokio::test]
async fn a_run_killed_while_the_hooks_continuation_loads_does_not_resume_as_an_end() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([end_call("first")]);
    let mut agent = explicit_durable(&p, &store);
    let host = Arc::new(DiesLoadingItsContinuation::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    kill_when(
        &host.loading,
        agent.run_durable(&key, "go", &mut no_events()),
    )
    .await;
    drop(agent);

    let p2 = ScriptedProvider::new([end_call("last")]);
    let mut agent = explicit_durable(&p2, &store);
    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    // Only "not resumed as an accepted end": how the resume finishes the open
    // EndTurn (redone, then another model call) is T88's to change.
    assert_eq!(resumed.served, Served::Resumed);
    assert!(
        !p2.requests().is_empty(),
        "resumed as an accepted end with no model call"
    );
}
