//! A side question is answered while a turn runs, from the turn's messages
//! so far, never waiting for the turn; a session that cannot answer one, or
//! has ended, says so with the code a program reads.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;

use haest_core::{
    Agent, AgentControl, AgentDeps, AgentOptions, AgentView, Effort, EventSink, Message,
    ModelError, SharedDeps, ShutWorkspace, Tools, TurnOutcome, Usage,
    caps::ConversationCaps,
    error::BoxError,
    ledger::{Ledger, NoLedgerHooks},
    side_question::{SideExchange, SideQuestionError},
    testing::{ScriptedProvider, text_answer},
};
use haest_wire::{
    CLOSED, INVALID_REQUEST, MODEL_ERROR, NO_ANSWER, NO_MODEL, Outbound, RETRY_LATER, State,
};

use super::{
    hub,
    support::{Recorded, Stall, agent, answers, eventually, stalling_agent, until, within},
};
use tokio::sync::Notify;

use crate::{Backend, Body, Control, Driven, DrivenStatus, Frame, Input, SessionError, start};

#[tokio::test]
async fn a_side_question_is_answered_while_a_turn_runs() {
    let then = answers(&["It waits on its model."]);
    let stall = Stall::new(then.clone());
    let session = start(stalling_agent(&stall), hub());
    session.submit(Input::human("think hard")).unwrap();
    eventually(|| stall.calls() == 1).await;
    let seq = session.hub().last_seq();

    let earlier = [SideExchange::new("are you there?", "Yes.")];
    let asked = Backend::side_question(&session, "what are you doing?", &earlier);
    let answered = tokio::time::timeout(Duration::from_secs(5), asked).await;
    let answer = answered.expect("it waited for the turn").unwrap();
    assert_eq!(answer.response, "It waits on its model.");
    assert_eq!(answer.model_spec, "stall:m");

    let sent = &then.requests()[0].messages;
    assert!(matches!(&sent[0], Message::User(u) if u.content == "think hard"));
    assert_eq!(
        sent.len(),
        4,
        "the turn's input, the earlier exchange, the question"
    );
    assert_eq!(session.hub().last_seq(), seq, "no frame in the stream");
    let now = session.snapshot().await.unwrap();
    assert_eq!(now.state, State::Running, "the turn goes on");

    session.control(Control::Interrupt).await.unwrap();
    session.idle().await;
    let kept = format!("{:?}", session.history().await.unwrap().messages);
    assert!(kept.contains("think hard"), "{kept}");
    assert!(!kept.contains("what are you doing?"), "{kept}");
    assert!(!kept.contains("It waits on its model."), "{kept}");
    session.close().await;
}

/// A question whose model call is still out when the session closes ends
/// as closed: the call is given up with it.
#[tokio::test]
async fn a_side_question_still_out_when_the_session_closes_ends_closed() {
    let stall = Stall::new(answers(&[]));
    let session = start(stalling_agent(&stall), hub());
    let asked = tokio::spawn({
        let session = session.clone();
        async move { session.side_question("anything?", &[]).await }
    });
    eventually(|| stall.calls() == 1).await;
    session.close().await;
    let err = asked.await.unwrap().unwrap_err();
    assert!(matches!(err, SessionError::Closed), "{err:?}");
    assert_eq!(err.code(), Some(CLOSED));
}

/// A conversation whose close waits until let go, saying when it began:
/// the save at the end of a session, which can take a while.
struct SlowClose {
    agent: Agent,
    closing: Arc<AtomicBool>,
    release: Arc<Notify>,
}

#[async_trait]
impl Driven for SlowClose {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        self.agent.run(input, sink).await
    }
    fn view(&self) -> Option<AgentView> {
        Some(self.agent.view())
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
    async fn close(&mut self) {
        self.closing.store(true, Ordering::SeqCst);
        self.release.notified().await;
    }
}

/// A question still out when the close begins ends as closed then, before
/// the conversation's last save: nothing it would spend lands after it.
#[tokio::test]
async fn a_side_question_ends_closed_as_the_close_begins() {
    let stall = Stall::new(answers(&[]));
    let (closing, release) = (Arc::new(AtomicBool::new(false)), Arc::new(Notify::new()));
    let driven = SlowClose {
        agent: stalling_agent(&stall),
        closing: closing.clone(),
        release: release.clone(),
    };
    let session = start(driven, hub());
    let asked = tokio::spawn({
        let session = session.clone();
        async move { session.side_question("anything?", &[]).await }
    });
    eventually(|| stall.calls() == 1).await;
    let closed = tokio::spawn({
        let session = session.clone();
        async move { session.close().await }
    });
    eventually(|| closing.load(Ordering::SeqCst)).await;

    let err = within(asked).await.unwrap().unwrap_err();
    assert!(matches!(err, SessionError::Closed), "{err:?}");
    let late = within(session.side_question("anything?", &[])).await;
    assert!(matches!(late, Err(SessionError::Closed)), "{late:?}");
    release.notify_one();
    within(closed).await.unwrap();
}

#[tokio::test]
async fn a_closed_session_refuses_a_side_question_as_closed() {
    let session = start(agent(&answers(&[]), Tools::new()), hub());
    session.close().await;
    let err = session.side_question("anything?", &[]).await.unwrap_err();
    assert!(matches!(err, SessionError::Closed), "{err:?}");
}

/// A conversation that hands the session no view of itself answers no side
/// question: refused at once, and no model is asked.
#[tokio::test]
async fn a_conversation_with_no_view_refuses_a_side_question() {
    let model = answers(&["never"]);
    let session = start(Recorded::new(agent(&model, Tools::new()), 0), hub());
    let err = session.side_question("anything?", &[]).await.unwrap_err();
    assert!(matches!(err, SessionError::Unsupported { .. }), "{err:?}");
    assert!(model.requests().is_empty());
    session.close().await;
}

/// Each way a side question fails has the code a program tells it by.
#[test]
fn each_failure_has_its_code() {
    let side = |e: SideQuestionError| SessionError::SideQuestion(e).code();
    let usage = Usage::default;
    let no_model = ModelError::BadSpec { spec: "x:y".into() };
    assert_eq!(side(SideQuestionError::Model(no_model)), Some(NO_MODEL));
    let failed = SideQuestionError::Failed {
        message: "overloaded".into(),
        usage: usage(),
    };
    assert_eq!(side(failed), Some(MODEL_ERROR));
    let nothing = SideQuestionError::NoAnswer {
        why: "empty response".into(),
        usage: usage(),
    };
    assert_eq!(side(nothing), Some(NO_ANSWER));
    let cancelled = SideQuestionError::Cancelled { usage: usage() };
    assert_eq!(side(cancelled), Some(CLOSED));
    assert_eq!(side(SideQuestionError::NoQuestion), Some(INVALID_REQUEST));
    assert_eq!(SessionError::TurnRuns.code(), Some(RETRY_LATER));
    assert_eq!(SessionError::Held.code(), None);
}

/// A bare agent over `model` whose spend goes on `ledger`.
fn charged_agent(model: &ScriptedProvider, ledger: &Ledger) -> Agent {
    let shared = SharedDeps::new(model.resolver(), "/", ShutWorkspace).with_ledger(ledger.clone());
    let deps = AgentDeps::new(shared, Tools::new(), "");
    Agent::new(deps, AgentOptions::new("scripted:m"))
}

/// What a side question cost is the conversation's: on its ledger, and in
/// the `usd` of a status frame that goes out before the answer comes back,
/// so a peer that meters the conversation by its status hears of it.
#[tokio::test]
async fn a_side_question_between_turns_publishes_its_spend() {
    let mut priced = text_answer("Blue.");
    priced.usage.cost_usd = Some(0.25);
    let model = ScriptedProvider::new([priced]);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let session = start(charged_agent(&model, &ledger), hub());
    let mut sub = session.subscribe(0);
    until(&mut sub, |f| {
        matches!(f.body, Body::Wire(Outbound::Status(_)))
    })
    .await;
    let seq = session.hub().last_seq();

    let answer = session.side_question("which colour?", &[]).await.unwrap();
    assert_eq!(answer.usage.cost_usd, Some(0.25));
    assert_eq!(ledger.usd(), 0.25);
    assert!(
        session.hub().last_seq() > seq,
        "published before the answer"
    );
    let usd = |f: &Frame| match &f.body {
        Body::Wire(Outbound::Status(s)) => s.usd,
        _ => None,
    };
    let frames = until(&mut sub, |f| usd(f).is_some()).await;
    assert_eq!(usd(frames.last().unwrap()), Some(0.25));
    session.close().await;
}

/// A conversation over its budget asks the model nothing: refused with the
/// code a program tells it by.
#[tokio::test]
async fn a_side_question_over_the_budget_is_refused_with_its_code() {
    let model = answers(&["never"]);
    let caps = ConversationCaps {
        max_usd: 1.0,
        ..ConversationCaps::default()
    };
    let ledger = Ledger::new(caps, NoLedgerHooks);
    ledger.charge(&Usage {
        cost_usd: Some(1.0),
        ..Usage::default()
    });
    let session = start(charged_agent(&model, &ledger), hub());
    let err = session.side_question("anything?", &[]).await.unwrap_err();
    assert_eq!(err.code(), Some("over_budget"), "{err:?}");
    assert!(model.requests().is_empty());
    session.close().await;
}
