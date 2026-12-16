//! A compaction while a turn waits (the human's /compact): the Wait call
//! stays open, so the turn goes on when it wakes, in this process or after a
//! restart, and its call is answered with what woke it.

use haest_core::Message;
use tokio_util::sync::CancellationToken;

use super::*;

/// A short conversation, then a turn that waits for the event "go", then a
/// compaction; the model's answers, the summary's included, from `model`.
async fn compacted_while_waiting(fs: &Arc<MemFs>, model: &ScriptedProvider) -> Runtime<Recorded> {
    let mut rt = built(fs, durable(), model, Resume::New).await;
    let end = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    turn_that_waits(&mut rt).await;
    rt.compact(&CancellationToken::new()).await.unwrap();
    rt.hooks().flush().await;
    rt
}

fn script() -> ScriptedProvider {
    ScriptedProvider::new([
        text_answer("hello"),
        tool_answer(&[("w1", "Wait", json!({"event": "go", "reason": "the go"}))]),
        text_answer("SUMMARY"),
        text_answer("went"),
    ])
}

/// Whether the Wait call is still open: no result for it in `history`.
fn open(history: &[Message]) -> bool {
    !history
        .iter()
        .any(|m| matches!(m, Message::Tool(r) if r.tool_call_id == "w1"))
}

#[tokio::test]
async fn a_compaction_while_a_turn_waits_leaves_its_call_open_and_the_event_reaches_it() {
    let fs = Arc::new(MemFs::new());
    let model = script();
    let mut rt = compacted_while_waiting(&fs, &model).await;
    assert_eq!(model.requests().len(), 3, "the summary was asked for");
    let summary_read: Vec<bool> = (model.requests()[2].messages.iter())
        .filter_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == "w1" => Some(r.is_error),
            _ => None,
        })
        .collect();
    assert_eq!(summary_read, [false], "the summary read the call as open");
    assert!(open(rt.agent().history()));
    assert!(rt.waiting().is_some(), "it still waits");

    rt.wake("go", json!({"build": 7})).await.unwrap();
    let input = rt.next_agent_turn().expect("the woken turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
    assert!(wait_result(&model.requests()[3]).contains("\"build\":7"));
}

#[tokio::test]
async fn after_a_compaction_while_a_turn_waits_a_restart_still_finds_it_waiting() {
    let fs = Arc::new(MemFs::new());
    let rt = compacted_while_waiting(&fs, &script()).await;
    let id = rt.session_id();
    drop(rt);

    let second = ScriptedProvider::new([text_answer("SUMMARY 2"), text_answer("went")]);
    let mut rt = built(&fs, durable(), &second, Resume::Id(id)).await;
    assert!(
        open(rt.agent().history()),
        "the replayed compaction left it open"
    );
    assert!(rt.waiting().is_some_and(|w| !w.woken));
    // A second compaction before it wakes leaves it open too.
    rt.compact(&CancellationToken::new()).await.unwrap();
    assert!(open(rt.agent().history()));
    rt.wake("go", json!({"build": 8})).await.unwrap();
    let input = rt.next_agent_turn().expect("the woken turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
    let asked = second.requests();
    assert!(wait_result(asked.last().unwrap()).contains("\"build\":8"));
}

/// A session whose last plain turn was killed mid-tool, resumed with
/// durable turns and compacted before a turn that waits: its event lets the
/// turn go on (the file replays to the history the agent had).
#[tokio::test]
async fn a_wait_after_compacting_a_resumed_cut_off_call_goes_on() {
    use haest_core::session::{JsonlSessionFile, SessionRecord, SessionSink};
    let fs = Arc::new(MemFs::new());
    let file = JsonlSessionFile::new(fs.clone(), "/data", "old1").unwrap();
    file.create("old1", std::path::Path::new("/w"), 0)
        .await
        .unwrap();
    for message in [
        Message::user("build it"),
        Message::Assistant(tool_answer(&[("c1", "Bash", json!({"command": "make"}))])),
    ] {
        file.append(&SessionRecord::Message {
            t: 0,
            n: None,
            message,
        });
    }
    file.flush().await.unwrap();
    drop(file);

    let model = ScriptedProvider::new([
        text_answer("SUMMARY"),
        tool_answer(&[("w1", "Wait", json!({"event": "go", "reason": "the go"}))]),
        text_answer("went"),
    ]);
    let mut rt = built(&fs, durable(), &model, Resume::Id("old1".into())).await;
    rt.compact(&CancellationToken::new()).await.unwrap();
    turn_that_waits(&mut rt).await;
    rt.wake("go", json!({"build": 7})).await.unwrap();
    let input = rt.next_agent_turn().expect("the woken turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
}
