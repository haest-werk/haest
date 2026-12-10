//! What lands right after a run's answer that ends its turn on its own
//! (T92): steering queued by then (T68), or the host's continuation from
//! `before_turn_end`. A run stopped while that input's media loads resumes
//! with the input still queued, never with the answer read as a turn the
//! host already let through.

use std::sync::atomic::AtomicUsize;

use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    deps::AgentHooks,
    error::BoxError,
    events::TurnOutcome,
    messages::{MediaPart, StopReason},
    run::{Served, replay_run},
    testing::text_answer,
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

#[tokio::test]
async fn a_run_dropped_while_steering_loads_at_its_end_resumes_with_the_steering() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([text_answer("done"), text_answer("after steering")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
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

    // Nothing of the steering landed: the answer is in the records, the
    // input is back in the queue.
    let run = replay_run(&store.lines(&key).join("\n")).unwrap();
    assert_eq!(run.pending.len(), 0, "{:?}", run.pending);
    assert_eq!(agent.control().queued(), 1, "the dropped step put it back");

    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(resumed.served, Served::Resumed);
    assert_eq!(resumed.stop_reason, StopReason::EndTurn);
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
/// loads the first time: the process dies there. The next load goes through.
#[derive(Default)]
struct DiesLoadingItsContinuation {
    loading: Notify,
    stuck: AtomicBool,
    /// Ends asked so far: continue on the first two (the killed run's and
    /// its resume's re-asking), let the next end stand.
    asks: AtomicUsize,
}

#[async_trait]
impl AgentHooks for DiesLoadingItsContinuation {
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == GO_ON && !self.stuck.swap(true, Ordering::SeqCst) {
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
        let asked = self.asks.fetch_add(1, Ordering::SeqCst);
        Ok(if asked < 2 { Some(GO_ON.into()) } else { None })
    }
}

/// T68 review 2, B2, at the implicit end (T92): a run killed while the
/// hook's continuation loads its media. Its resume asks the hook again
/// about the landed answer (it cannot tell the first asking from an
/// accepted end), the continuation lands this time, and the turn goes on
/// with a model call.
#[tokio::test]
async fn a_run_killed_while_the_hooks_continuation_loads_does_not_resume_as_an_end() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let host = Arc::new(DiesLoadingItsContinuation::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    kill_when(
        &host.loading,
        agent.run_durable(&key, "go", &mut no_events()),
    )
    .await;
    drop(agent);

    let p2 = ScriptedProvider::new([text_answer("after")]);
    let (mut agent, _) = durable(&p2, &store, &[], None);
    agent.map_deps(|d| d.with_hooks(host));
    let resumed = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();

    assert_eq!(resumed.served, Served::Resumed);
    assert_eq!(
        p2.requests().len(),
        1,
        "resumed as an accepted end with no model call"
    );
    let sent = &p2.requests()[0].messages;
    assert!(matches!(sent.last(), Some(Message::User(u)) if u.content == GO_ON));
}
