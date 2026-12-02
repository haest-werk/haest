//! A side question is answered while a turn runs, from the turn's messages
//! so far, never waiting for the turn; a session that cannot answer one, or
//! has ended, says so with the code a program reads.

use std::time::Duration;

use haest_core::{
    Message, ModelError, Tools, Usage,
    side_question::{SideExchange, SideQuestionError},
};
use haest_wire::{CLOSED, INVALID_REQUEST, MODEL_ERROR, NO_ANSWER, NO_MODEL, RETRY_LATER, State};

use super::{
    hub,
    support::{Recorded, Stall, agent, answers, eventually, stalling_agent},
};
use crate::{Backend, Control, Input, SessionError, start};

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
