//! A wait whose records hold one a newer haest wrote on its Wait call's
//! behalf, of a kind this haest does not know.

use haest_core::{fs::Fs, session::SessionRecord};

use super::*;

/// A turn waits for the event `deploy` and nothing else; a newer haest
/// records on the Wait call's behalf something this one does not know, and
/// stops before the turn goes on. Whatever ended the wait does not end it
/// again, so a resume goes on with it at once. It waited for good: the
/// record was skipped, and the wait read as one still waiting for its
/// event.
#[tokio::test]
async fn a_wait_a_newer_haest_ended_goes_on_at_once() {
    let fs = Arc::new(MemFs::new());
    let first = waits(json!({"event": "deploy", "reason": "the deploy"}));
    let mut rt = built(&fs, durable(), &first, Resume::New).await;
    let id = rt.session_id();
    turn_that_waits(&mut rt).await;
    let run = rt.waiting().expect("it waits").run.clone();
    drop(rt);
    let newer = SessionRecord::ToolState {
        t: 9,
        key: run.effect_key("w1"),
        call_id: "w1".into(),
        state: json!({"wait": "cancelled", "by": "a newer haest"}),
    };
    let line = format!("{}\n", serde_json::to_string(&newer).unwrap());
    let path = std::path::Path::new("/data/sessions").join(format!("{id}.jsonl"));
    fs.append(&path, line.as_bytes()).await.unwrap();

    let second = ScriptedProvider::new([text_answer("on")]);
    let mut rt = built(&fs, durable(), &second, Resume::Id(id)).await;
    let woken = rt.waiting().is_some_and(|w| w.woken);
    assert!(woken, "the wait ended: {:?}", rt.waiting());
    let gone = rt.wake("deploy", Value::Null).await;
    assert!(matches!(gone, Err(WakeError::Woken)), "{gone:?}");
    let input = rt.next_agent_turn().expect("it goes on at once");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
    let read = wait_result(&second.requests()[0]);
    assert!(
        read.contains("\"deploy\"") && read.contains("Wait"),
        "{read}"
    );
}
