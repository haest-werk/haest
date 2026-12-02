//! Input sent after a change that waits for the running turn: after a
//! rewind it waits too, and runs as a turn of its own once the cut is made,
//! never steered into the turn the rewind then cuts; after a change a later
//! input need not come after (the effort), it steers in as ever.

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

/// A turn "first" waits on a tool; `change` is sent, then a turn
/// "second", then the tool is let go. What the conversation was asked, in
/// order, and what each model call read from a person.
async fn change_then_turn(change: Control) -> (Vec<String>, Vec<Vec<String>>) {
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
    // The change waits for the turn; the turn after it is sent next.
    let changed = tokio::spawn({
        let s = session.clone();
        async move { s.control(change).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let second = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("second")).await }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    go.notify_one();

    let _ = within(first).await.unwrap().unwrap();
    within(changed).await.unwrap().unwrap();
    let second = within(second).await.unwrap().unwrap();
    assert_eq!(second.stop_reason, StopReason::EndTurn);
    session.close().await;
    let asked = log.lock().unwrap().clone();
    (asked, user_texts(&model))
}

#[tokio::test]
async fn a_turn_sent_after_a_waiting_rewind_runs_after_the_cut() {
    let (asked, read) = change_then_turn(rewind(SESSION, 1)).await;
    assert_eq!(asked, ["turn first", "rewind 1", "turn second"]);
    // The first turn never read it: the cut would have taken it.
    assert_eq!(read[1], ["first"], "{read:?}");
}

/// "Stop, do this instead" after an effort change reaches the model at the
/// running turn's next step, not once the turn is over.
#[tokio::test]
async fn a_turn_sent_after_a_waiting_effort_change_still_steers_in() {
    let (asked, read) = change_then_turn(Control::SetEffort(Some(Effort::High))).await;
    assert_eq!(asked, ["turn first"], "no turn of its own");
    assert_eq!(read[1], ["first", "second"], "{read:?}");
}
