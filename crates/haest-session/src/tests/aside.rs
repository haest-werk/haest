//! A peer's controls of the background work reach it while the session
//! runs, and never once it is closed.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use async_trait::async_trait;
use haest_core::{
    Agent, AgentControl, Effort, EventSink, Message, Tools, TurnInput, TurnOutcome, error::BoxError,
};

use super::{
    hub,
    support::{agent, answers},
};
use crate::{Aside, AsideRef, Control, Driven, DrivenStatus, SessionError, start};

/// Background work that counts each stop it is asked for.
#[derive(Default)]
struct CountsStops(AtomicUsize);

impl Aside for CountsStops {
    fn stop_job(&self, _id: &str) -> Result<(), BoxError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// An agent whose background work is `aside`.
struct WithAside {
    agent: Agent,
    aside: Arc<CountsStops>,
}

#[async_trait]
impl Driven for WithAside {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        self.agent.run(input, sink).await
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    fn status(&self) -> DrivenStatus {
        Driven::status(&self.agent)
    }
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Driven::set_model_spec(&mut self.agent, spec)
    }
    fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
    }
    async fn clear(&mut self) -> Result<(), BoxError> {
        Ok(())
    }
    fn aside(&self) -> Option<AsideRef> {
        Some(self.aside.clone().into())
    }
}

#[tokio::test]
async fn a_closed_session_s_background_work_is_not_reached() {
    let aside = Arc::new(CountsStops::default());
    let driven = WithAside {
        agent: agent(&answers(&[]), Tools::new()),
        aside: aside.clone(),
    };
    let session = start(driven, hub());
    session
        .control(Control::StopJob("b1".into()))
        .await
        .unwrap();
    assert_eq!(aside.0.load(Ordering::SeqCst), 1, "reached while it runs");

    session.close().await;
    let after = session.control(Control::StopJob("b1".into())).await;
    assert!(matches!(after, Err(SessionError::Closed)), "{after:?}");
    assert_eq!(aside.0.load(Ordering::SeqCst), 1, "not reached once closed");
}
