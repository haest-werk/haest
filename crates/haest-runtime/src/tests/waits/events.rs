//! Events sent to a turn that waits: a second wait in the same turn is not
//! woken by the first one's event, even under a provider that repeats call
//! ids.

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
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(
        end.stop_reason,
        StopReason::Waiting,
        "the model waits again"
    );
    assert!(rt.waiting().is_some_and(|w| !w.woken), "not woken yet");
    assert_eq!(rt.next_agent_turn(), None, "no second event, no turn");
    rt.wake("go", json!({"n": 2})).await.unwrap();
    let input = rt.next_agent_turn().expect("the second wait is over");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let Some(Message::Tool(r)) = model.requests()[2].messages.last().cloned() else {
        panic!("the second Wait's result last");
    };
    assert!(r.content.contains("\"n\":2"), "{}", r.content);
}
