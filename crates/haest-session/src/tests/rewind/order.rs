//! Input sent after a rewind that waits for the running turn waits too: it
//! runs as a turn of its own once the cut is made, never steered into the
//! turn the rewind then cuts.

use super::*;

/// What each model call read from a person, call by call.
fn user_texts(model: &ScriptedProvider) -> Vec<Vec<String>> {
    (model.requests().iter())
        .map(|req| {
            (req.messages.iter())
                .filter_map(|m| match m {
                    Message::User(u) => Some(u.content.clone()),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn a_turn_sent_after_a_waiting_rewind_runs_after_the_cut() {
    let go = Arc::new(Notify::new());
    let model = waits_then(&["first done", "second done"]);
    let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
    let (numbers, log) = Numbers::new(agent(&model, wait));
    let session = start(numbers, hub());

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| model.requests().len() == 1).await;
    // The rewind waits for the turn; the turn after it is sent next.
    let cut = tokio::spawn({
        let s = session.clone();
        async move { s.control(rewind(SESSION, 1)).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let second = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("second")).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    go.notify_one();

    let _ = within(first).await.unwrap().unwrap();
    within(cut).await.unwrap().unwrap();
    let second = within(second).await.unwrap().unwrap();
    assert_eq!(second.stop_reason, StopReason::EndTurn);
    assert_eq!(
        *log.lock().unwrap(),
        ["turn first", "rewind 1", "turn second"]
    );
    // The first turn never read it: the cut would have taken it.
    let read = user_texts(&model);
    assert_eq!(read[1], ["first"], "{read:?}");
    session.close().await;
}
