//! Input sent while a turn runs, as [`Driven::steers_input`] says
//! (`queued_input`): it joins the turn at its next step, or waits for the
//! turn to end and runs as a turn of its own after it.

use super::*;
use haest_core::AssistantMessage;

use crate::{Driven, Frame};

/// A [`Recorded`] conversation over a model that calls `Wait` once, then
/// answers each of `then` with its text; its rewriter marks a person's text.
fn waiting_conversation(go: &Arc<Notify>, then: &[&str], steers: bool) -> Recorded {
    waiting_then(go, then.iter().map(|t| text_answer(t)), steers)
}

/// [`waiting_conversation`], its answers after the first `Wait` as given.
fn waiting_then(
    go: &Arc<Notify>,
    then: impl IntoIterator<Item = AssistantMessage>,
    steers: bool,
) -> Recorded {
    let first = tool_answer(&[("c1", "Wait", json!({}))]);
    let model = ScriptedProvider::new(std::iter::once(first).chain(then));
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
    // It reached the driver and waits, counted, before the call answers.
    within(async {
        while session.snapshot().await.unwrap().queued != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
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

/// Whether `frame` is a status of the running turn saying `queued` wait.
fn running_with(frame: &Frame, queued: usize) -> bool {
    matches!(&frame.body, Body::Wire(Outbound::Status(s)) if s.state == State::Running && s.queued == queued)
}

/// Input steered into a running turn waits until the turn's next step:
/// a status says so as it arrives, one more once its text reaches the
/// control (same count, listed), and another, once it entered the
/// conversation, says nothing waits, while the turn still runs (T68: a
/// front end shows what waits from the status alone). The turn's own
/// prompt entering sends no status of its own; the assertion below
/// stops at the first counted status, the arrival's.
#[tokio::test]
async fn steered_input_is_counted_as_it_arrives_and_not_once_it_landed() {
    let go = Arc::new(Notify::new());
    // After the input landed the turn waits once more, so it still runs
    // when the status comes.
    let again = tool_answer(&[("c2", "Wait", json!({}))]);
    let recorded = waiting_then(&go, [again, text_answer("both done")], true);
    let log = recorded.log.clone();
    let session = start(recorded, hub());
    let mut sub = session.subscribe(0);

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| log.lock().unwrap().len() >= 2).await;
    let second = session.send_input(Input::human("second")).unwrap();
    let before = until(&mut sub, |f| running_with(f, 1)).await;
    let prompt = (before.iter())
        .position(|f| matches!(&f.body, Body::Loop(LoopEvent::User { .. })))
        .expect("the turn's prompt entered");
    let statuses = (before[prompt..].iter())
        .filter(|f| matches!(&f.body, Body::Wire(Outbound::Status(_))))
        .count();
    assert_eq!(
        statuses, 1,
        "only the input's, none for the prompt: {before:?}"
    );
    go.notify_one();
    let frames = until(&mut sub, |f| running_with(f, 0)).await;
    assert!(
        (frames.iter()).any(|f| matches!(&f.body, Body::Loop(LoopEvent::User { .. }))),
        "it entered first: {frames:?}"
    );
    go.notify_one();
    until(&mut sub, turn_end).await;
    let _ = within(first).await.unwrap().unwrap();
    let _ = within(second).await.unwrap();
    session.close().await;
}

/// Whether `frame` is a running status listing `text` as waiting.
fn running_listing(frame: &Frame, text: &str) -> bool {
    matches!(&frame.body, Body::Wire(Outbound::Status(s)) if s.state == State::Running && s.waiting.iter().any(|t| t == text))
}

/// Input steered into a running turn is listed by its text in the
/// snapshot once steered ([`AgentControl::queued_texts`], rewritten, as
/// the model will read it) and drops out once it landed and the turn
/// ended (T3). A status frame carries the text as it arrives: the count
/// does not change when steering leaves the rewriter for the control,
/// so that move publishes on its own.
#[tokio::test]
async fn steered_input_is_listed_by_its_text_until_it_lands() {
    let go = Arc::new(Notify::new());
    let recorded = waiting_conversation(&go, &["both done"], true);
    let log = recorded.log.clone();
    let session = start(recorded, hub());
    let mut sub = session.subscribe(0);

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| log.lock().unwrap().len() >= 2).await;
    let second = session.send_input(Input::human("second")).unwrap();
    until(&mut sub, |f| running_listing(f, "[R] second")).await;
    assert_eq!(
        session.snapshot().await.unwrap().waiting,
        ["[R] second"],
        "listed by its text until it lands"
    );
    go.notify_one();

    let _ = within(first).await.unwrap().unwrap();
    let _ = within(second).await.unwrap();
    assert!(
        session.snapshot().await.unwrap().waiting.is_empty(),
        "landed: nothing waits by text"
    );
    session.close().await;
}

/// Input held for a turn of its own (`after_turn`) is listed in the
/// snapshot by its text as sent (the rewriter has not run on it yet)
/// while it waits in `deferred`, and drops out as its turn runs (T3).
#[tokio::test]
async fn deferred_input_is_listed_by_its_text_until_its_turn_runs() {
    let go = Arc::new(Notify::new());
    let recorded = waiting_conversation(&go, &["first done", "second done"], false);
    let log = recorded.log.clone();
    let session = start(recorded, hub());
    let mut sub = session.subscribe(0);

    let first = tokio::spawn({
        let s = session.clone();
        async move { s.turn(Input::human("first")).await }
    });
    eventually(|| log.lock().unwrap().len() >= 2).await;
    let second = session.send_input(Input::human("second")).unwrap();
    until(&mut sub, |f| running_listing(f, "second")).await;
    assert_eq!(
        session.snapshot().await.unwrap().waiting,
        ["second"],
        "listed by its text until its turn runs"
    );
    go.notify_one();

    let _ = within(first).await.unwrap().unwrap();
    let _ = within(second).await.unwrap();
    assert!(
        session.snapshot().await.unwrap().waiting.is_empty(),
        "ran: nothing waits by text"
    );
    session.close().await;
}

/// The default [`Driven::steers_input`] steers.
#[test]
fn a_conversation_steers_input_by_default() {
    let model = answers(&[]);
    assert!(agent(&model, Tools::new()).steers_input());
}
