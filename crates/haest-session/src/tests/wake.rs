//! An event sent while a turn runs: nothing waits for one then (a turn
//! waits only once it has ended), so it is refused at once, never kept to
//! be delivered after the turn. Between turns it reaches the conversation.

use super::*;

#[tokio::test]
async fn an_event_sent_while_a_turn_runs_is_refused_at_once_and_never_delivered() {
    let go = Arc::new(Notify::new());
    let model = waits_then(&["done"]);
    let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
    let recorded = Recorded::new(agent(&model, wait), 0);
    let log = recorded.log.clone();
    let session = start(recorded, hub());
    let turn = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("go")).await }
    });
    eventually(|| model.requests().len() == 1).await;
    let wake = || Control::Wake {
        event: "deploy".into(),
        payload: json!({"build": 7}),
    };
    // Answered while the turn still runs: it is not waited for.
    let sent = within(session.control(wake())).await;
    assert!(
        matches!(sent, Err(SessionError::Control { .. })),
        "{sent:?}"
    );
    go.notify_one();
    let end = turn.await.unwrap().unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    session.settled().await;
    let woken = |log: &[Asked]| log.iter().filter(|a| matches!(a, Asked::Wake(_))).count();
    assert_eq!(
        woken(&log.lock().unwrap()),
        0,
        "never delivered after the turn"
    );

    within(session.control(wake())).await.unwrap();
    assert_eq!(
        woken(&log.lock().unwrap()),
        1,
        "between turns it reaches it"
    );
    session.close().await;
}
