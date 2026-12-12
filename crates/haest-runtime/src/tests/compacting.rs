//! The human's /compact in a whole conversation, run as a host's job: the
//! stream says `compacting` while its summary call runs and `idle` once it
//! ends, however it ends (the host stops it, the session closes on it, or
//! a program's interrupt stops it where the session runs its slash
//! commands).

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, ModelError, Provider, ProviderEvent, ProviderRequest, ResolvedModel,
    StopReason, fs::MemFs, provider::ProviderStream, testing::text_answer,
};
use haest_session::{Backend, Body, Control, Hub, Input, SessionHandle, Subscription, start};
use haest_wire::{Outbound, State};
use tokio_util::sync::CancellationToken;

use super::hardcoded;
use crate::{
    BuildOptions, HubUi, Runtime, RuntimeInputs, SlashBackend, World, build, testkit::Deny,
};

/// A model that answers the first call (the turn) and holds every call
/// after it (the summary's) until it is stopped.
#[derive(Default)]
struct SummaryHolds {
    calls: AtomicUsize,
}

impl Provider for SummaryHolds {
    fn id(&self) -> &str {
        "holds"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Box::pin(stream::iter([ProviderEvent::Done(text_answer("hi"))]));
        }
        Box::pin(stream::once(async move {
            req.cancel.cancelled().await;
            let mut stopped = AssistantMessage::start("holds", &req.model);
            stopped.stop_reason = StopReason::Aborted;
            ProviderEvent::Done(stopped)
        }))
    }
}

/// A conversation on a [`SummaryHolds`] model, served as a session on
/// `hub` (its UI the hub's), with one turn in it: enough to compact.
async fn one_turn_in(hub: &Hub) -> SessionHandle<Runtime<HubUi>> {
    let model = Arc::new(SummaryHolds::default());
    let resolve = move |_: &str| -> Result<ResolvedModel, ModelError> {
        Ok(ResolvedModel::new(model.clone(), "m"))
    };
    let world = World::files(Arc::new(MemFs::new()));
    let inputs = RuntimeInputs::new(hardcoded(), world)
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    let rt = build(
        inputs,
        HubUi::new(hub.clone()),
        Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap();
    let session = start(rt, hub.clone());
    let turn = session.turn(Input::human("hello")).await.unwrap();
    assert_eq!(turn.stop_reason, StopReason::EndTurn, "{:?}", turn.error);
    session
}

/// The human's /compact, `stop` stopping it, run as a host's job.
fn compact(
    session: &SessionHandle<Runtime<HubUi>>,
    stop: &CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let (session, heed) = (session.clone(), stop.clone());
    tokio::spawn(async move {
        let _ = session
            .with(move |rt| Box::pin(async move { rt.slash("/compact", &heed).await }))
            .await;
    })
}

/// The next state the conversation's own status says, from `stream`.
async fn next_state(stream: &mut Subscription) -> Option<State> {
    let next = async {
        while let Some(frame) = stream.recv().await {
            if let Body::Wire(Outbound::Status(s)) = &frame.body
                && frame.path.is_main()
            {
                return Some(s.state);
            }
        }
        None
    };
    tokio::time::timeout(Duration::from_secs(5), next)
        .await
        .expect("no status within 5 s")
}

/// Stopped by its host (the terminal's Ctrl+C), it ends as it began: the
/// stream said `compacting`, and says `idle` again.
#[tokio::test]
async fn a_compaction_the_host_stops_says_compacting_then_idle() {
    let hub = Hub::new("s1");
    let session = one_turn_in(&hub).await;
    let mut stream = hub.subscribe(hub.last_seq());
    let stop = CancellationToken::new();
    let job = compact(&session, &stop);
    assert_eq!(next_state(&mut stream).await, Some(State::Compacting));
    stop.cancel();
    assert_eq!(next_state(&mut stream).await, Some(State::Idle));
    job.await.unwrap();
    session.close().await;
}

/// A session closed while its compaction runs drops the job where it
/// waits: the stream still says `idle` before it ends, so no peer shows a
/// compaction that never ends.
#[tokio::test]
async fn a_compaction_the_session_closes_on_says_idle_before_the_end() {
    let hub = Hub::new("s1");
    let session = one_turn_in(&hub).await;
    let mut stream = hub.subscribe(hub.last_seq());
    let job = compact(&session, &CancellationToken::new());
    assert_eq!(next_state(&mut stream).await, Some(State::Compacting));
    session.close().await;
    assert_eq!(next_state(&mut stream).await, Some(State::Idle));
    assert_eq!(next_state(&mut stream).await, None, "the stream ended");
    job.await.unwrap();
}

/// Where the session runs a person's slash commands (`SlashBackend`: a
/// background session, `haest attach`'s), a program's interrupt stops the
/// /compact that runs, as it stops a turn: an attached terminal's Ctrl+C
/// has something to stop.
#[tokio::test]
async fn an_interrupt_stops_a_compaction_the_session_runs_itself() {
    let hub = Hub::new("s1");
    let session = one_turn_in(&hub).await;
    let backend = Arc::new(SlashBackend::new(
        session.clone(),
        HubUi::new(hub.clone()),
        "no exit",
    ));
    let mut stream = hub.subscribe(hub.last_seq());
    let typed = backend.clone();
    let job = tokio::spawn(async move { typed.submit(Input::human("/compact")).await });
    assert_eq!(next_state(&mut stream).await, Some(State::Compacting));
    backend.control(Control::Interrupt).await.unwrap();
    assert_eq!(next_state(&mut stream).await, Some(State::Idle));
    job.await.unwrap().unwrap();
    session.close().await;
}
