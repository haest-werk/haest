//! Events sent to a turn that waits: a second wait in the same turn is not
//! woken by the first one's event, even under a provider that repeats call
//! ids; an event sent twice is delivered once.

use super::*;

#[tokio::test]
async fn a_second_wait_under_a_repeated_call_id_waits_for_its_own_event() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[(
            "call-1",
            "Wait",
            json!({"event": "go", "reason": "the first go"}),
        )]),
        tool_answer(&[(
            "call-1",
            "Wait",
            json!({"event": "go", "reason": "the second go"}),
        )]),
        text_answer("went twice"),
    ]);
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    let end = rt.human_turn("wait twice", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::Waiting);
    rt.wake("go", json!({"n": 1})).await.unwrap();
    let input = rt.next_agent_turn().expect("the first wait is over");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(
        end.stop_reason,
        StopReason::Waiting,
        "the model waits again"
    );
    assert!(rt.waiting().is_some_and(|w| !w.woken), "not woken yet");
    assert_eq!(rt.next_agent_turn(), None, "no second event, no turn");
    rt.wake("go", json!({"n": 2})).await.unwrap();
    let input = rt.next_agent_turn().expect("the second wait is over");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let Some(Message::Tool(r)) = model.requests()[2].messages.last().cloned() else {
        panic!("the second Wait's result last");
    };
    assert!(r.content.contains("\"n\":2"), "{}", r.content);
}

#[tokio::test]
async fn an_event_sent_again_before_the_turn_goes_on_is_refused_not_lost() {
    let fs = Arc::new(MemFs::new());
    let model = waits(json!({"event": "deploy", "reason": "the deploy"}));
    model.push(text_answer("ok"));
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    turn_that_waits(&mut rt).await;
    rt.wake("deploy", json!({"build": 1})).await.unwrap();
    let again = rt.wake("deploy", json!({"build": 2})).await;
    assert!(matches!(again, Err(WakeError::Woken)), "{again:?}");
    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let read = wait_result(&model.requests()[1]);
    assert!(
        read.contains("\"build\":1") && !read.contains("\"build\":2"),
        "{read}"
    );
}

#[cfg(feature = "session")]
#[tokio::test]
async fn over_a_session_an_event_sent_again_before_its_turn_runs_is_refused() {
    use haest_session::{Control, Hub, Input, start};

    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({"event": "go", "reason": "the go"}))]),
        text_answer("done"),
    ]);
    let rt = built(&fs, durable(), &model, Resume::New).await;
    let session = start(rt, Hub::new("s"));
    let end = session.turn(Input::human("wait for go")).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::Waiting);
    // Held (a terminal's prompt is up): the woken turn has not run yet when
    // an at-least-once sender delivers the same event again.
    let hold = session.hold().await.unwrap();
    let wake = || Control::Wake {
        event: "go".into(),
        payload: json!({"delivery": 1}),
    };
    session.control(wake()).await.unwrap();
    assert!(
        session.control(wake()).await.is_err(),
        "the second is refused"
    );
    drop(hold);
    session.settled().await;
    assert_eq!(model.requests().len(), 2, "one wait woken, once");
    session.close().await;
}

#[tokio::test]
async fn a_payload_too_big_for_the_models_context_is_refused_and_the_turn_still_waits() {
    let fs = Arc::new(MemFs::new());
    let model = waits(json!({"event": "deploy", "reason": "the deploy"}));
    model.push(text_answer("ok"));
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    turn_that_waits(&mut rt).await;
    let log = "x".repeat(haest_durable::MAX_PAYLOAD_BYTES);
    let big = rt.wake("deploy", json!({ "log": log })).await;
    assert!(
        matches!(big, Err(WakeError::TooBig { max, .. }) if max == haest_durable::MAX_PAYLOAD_BYTES),
        "{big:?}"
    );
    assert!(rt.waiting().is_some_and(|w| !w.woken), "it still waits");
    rt.wake("deploy", json!({"log": "/var/log/deploy.log"}))
        .await
        .unwrap();
    let input = rt.next_agent_turn().expect("goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert!(wait_result(&model.requests()[1]).contains("deploy.log"));
}

/// A provider that numbers its calls per answer: every Wait is `call-1`.
fn wait_again() -> haest_core::AssistantMessage {
    tool_answer(&[(
        "call-1",
        "Wait",
        json!({"event": "go", "reason": "the next go"}),
    )])
}

/// After a compaction summarised the first waits away, a later wait under
/// a repeated id is still not woken by an earlier wait's event: the run's
/// ids are unique against every id it used, not only the history it has.
#[tokio::test]
async fn a_wait_after_a_compaction_is_not_woken_by_an_earlier_waits_event() {
    let fs = Arc::new(MemFs::new());
    let mut answers: Vec<_> = (0..8).map(|_| wait_again()).collect();
    answers.push(text_answer("SUMMARY"));
    answers.push(wait_again());
    answers.push(text_answer("done"));
    let model = ScriptedProvider::new(answers);
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    let end = rt
        .human_turn("watch the deploys", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(end.stop_reason, StopReason::Waiting);
    for n in 1..=7 {
        rt.wake("go", json!({ "n": n })).await.unwrap();
        let input = rt.next_agent_turn().expect("the wait is over");
        let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::Waiting, "wait {n}");
        assert!(rt.waiting().is_some_and(|w| !w.woken), "wait {n} not woken");
    }
    rt.compact(&tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();
    rt.hooks().flush().await;
    rt.wake("go", json!({"n": 8})).await.unwrap();
    let input = rt.next_agent_turn().expect("the eighth wait is over");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::Waiting, "the ninth wait");
    let waiting = rt.waiting().cloned().expect("it waits");
    assert!(!waiting.woken, "no ninth event was sent");
    assert_eq!(rt.next_agent_turn(), None, "no event, no turn");
}
