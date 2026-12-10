//! Input sent while a turn runs, as [`Driven::steers_input`] says
//! (`queued_input`): it joins the turn at its next step, or waits for the
//! turn to end and runs as a turn of its own after it.

use super::*;
use crate::Driven;

/// A [`Recorded`] conversation over a model that calls `Wait` once, then
/// answers each of `then`; its rewriter marks a person's text.
fn waiting_conversation(go: &Arc<Notify>, then: &[&str], steers: bool) -> Recorded {
    let first = tool_answer(&[("c1", "Wait", json!({}))]);
    let model =
        ScriptedProvider::new(std::iter::once(first).chain(then.iter().map(|t| text_answer(t))));
    let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
    let mut recorded = Recorded::new(agent(&model, wait), 0);
    recorded.rewriter = Some(Marks.into());
    recorded.steers = steers;
    recorded
}

/// What the history's user messages say, in order.
fn user_texts(history: &[Message]) -> Vec<String> {
    (history.iter())
        .filter_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        })
        .collect()
}

/// With `steers_input` false (`queued_input = "after_turn"`), a person's
/// input sent while a turn runs is not read by it: it waits, counted, and
/// runs as a turn of its own once the turn ended, through the rewriter
/// once; its sender hears that turn's end, not the first one's.
#[tokio::test]
async fn after_turn_a_persons_input_sent_mid_turn_runs_as_its_own_turn() {
    let go = Arc::new(Notify::new());
    let recorded = waiting_conversation(&go, &["first done", "second done"], false);
    let log = recorded.log.clone();
    let session = start(recorded, hub());

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| log.lock().unwrap().len() >= 2).await;
    let second = session.send_input(Input::human("second")).unwrap();
    // It waits, counted as an input sent for a turn.
    within(async {
        while session.snapshot().await.unwrap().inputs != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    go.notify_one();

    let first = within(first).await.unwrap().unwrap();
    let second = within(second).await.unwrap();
    assert_eq!(first.stop_reason, StopReason::EndTurn);
    assert_eq!(second.stop_reason, StopReason::EndTurn);
    let history = session.history().await.unwrap().messages;
    assert_eq!(user_texts(&history), ["[R] first", "[R] second"]);
    let log = log.lock().unwrap().clone();
    assert_eq!(
        log,
        vec![
            Asked::Human("[R] first".into()),
            Asked::Run("[R] first".into()),
            Asked::Human("[R] second".into()),
            Asked::Run("[R] second".into()),
        ],
        "two turns, each rewritten once"
    );
    session.close().await;
}

/// With `steers_input` true (the default), the same input joins the
/// running turn at its next step, after the tool's result, rewritten once.
#[tokio::test]
async fn steering_a_persons_input_sent_mid_turn_joins_the_turn() {
    let go = Arc::new(Notify::new());
    let recorded = waiting_conversation(&go, &["both done"], true);
    let log = recorded.log.clone();
    let session = start(recorded, hub());

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| log.lock().unwrap().len() >= 2).await;
    let second = session.send_input(Input::human("second")).unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    go.notify_one();

    let _ = within(first).await.unwrap().unwrap();
    let _ = within(second).await.unwrap();
    let history = session.history().await.unwrap().messages;
    assert_eq!(user_texts(&history), ["[R] first", "[R] second"]);
    assert!(
        matches!(&history[2], Message::Tool(_)) && matches!(&history[3], Message::User(_)),
        "the input landed after the tool's result, in the turn: {history:?}"
    );
    assert_eq!(log.lock().unwrap().len(), 2, "one turn");
    session.close().await;
}

/// The default [`Driven::steers_input`] steers.
#[test]
fn a_conversation_steers_input_by_default() {
    let model = answers(&[]);
    assert!(agent(&model, Tools::new()).steers_input());
}
