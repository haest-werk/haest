//! Rewinds a running conversation makes more than once: tool results and
//! a loop guard numbered as their records are, rewinds after a rewind, and
//! a compaction right after one, each kept by a resume.

use haest_core::testing::tool_answer;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::*;

/// The model reads `/w/a.txt` three times the same way (the third trips
/// the loop guard's nudge), then answers.
fn reads_three_times() -> ScriptedProvider {
    let read = |id| tool_answer(&[(id, "Read", json!({"file_path": "/w/a.txt"}))]);
    ScriptedProvider::new([read("c1"), read("c2"), read("c3"), text_answer("done")])
}

/// The numbers the session file holds `rt`'s history under, in order.
async fn file_numbers(fs: &MemFs, rt: &Runtime<Recorded>) -> Vec<Option<u64>> {
    let saved = replay(&file_text(fs, rt).await);
    saved.numbers.of(&saved.messages)
}

#[tokio::test]
async fn tool_results_and_a_guard_carry_the_numbers_their_records_hold() {
    let fs = Arc::new(MemFs::from_files([("/w/a.txt", "a")]));
    let model = reads_three_times();
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    let named = turn(&mut rt, "read it").await;
    let kinds: Vec<_> = named.iter().map(|(kind, _)| *kind).collect();
    assert!(
        kinds.contains(&"tool_result") && kinds.contains(&"guard"),
        "{named:?}"
    );
    // Every message event is numbered, 1 up, as the file holds them.
    let numbers: Vec<_> = named.iter().map(|(_, n)| *n).collect();
    let all = (1..=named.len() as u64).map(Some).collect::<Vec<_>>();
    assert_eq!(numbers, all, "{named:?}");
    assert_eq!(file_numbers(&fs, &rt).await, all);
    assert_eq!(rt.hooks().numbers_of(rt.agent().history()), all);

    // A cut at the guard keeps it; one at an answer keeps its result.
    let guard = named.iter().find(|(kind, _)| *kind == "guard").unwrap().1;
    let guard = guard.unwrap();
    assert_eq!(rt.rewind(&rt.session_id(), guard).await.unwrap(), guard);
    assert_eq!(rt.agent().history().len() as u64, guard);
    assert_eq!(rt.rewind(&rt.session_id(), 2).await.unwrap(), 3);
    assert_eq!(texts(rt.agent().history())[0], "read it");
    assert_eq!(rt.agent().history().len(), 3);
}

#[tokio::test]
async fn rewinds_after_a_rewind_and_a_compaction_right_after_one_resume_as_they_ran() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        text_answer("one"),
        text_answer("two"),
        text_answer("three"),
        text_answer("the summary"),
        text_answer("four"),
        text_answer("five"),
    ]);
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    turn(&mut rt, "second").await;
    rt.rewind(&rt.session_id(), 2).await.unwrap();
    turn(&mut rt, "third").await;
    // A rewind after a rewind cuts from what the first one left, and a
    // number the first one dropped is gone for good.
    let gone = rt.rewind(&rt.session_id(), 3).await;
    assert!(
        matches!(gone, Err(RewindError::UnknownMessage { number: 3 })),
        "{gone:?}"
    );
    assert_eq!(rt.rewind(&rt.session_id(), 5).await.unwrap(), 5);
    assert_eq!(texts(rt.agent().history()), ["first", "one", "third"]);

    rt.compact(&CancellationToken::new()).await.unwrap();
    let numbers = rt.hooks().numbers_of(rt.agent().history());
    assert_eq!(numbers.first(), Some(&None), "the summary has no number");
    assert_eq!(
        turn(&mut rt, "fourth").await,
        [("user", Some(7)), ("assistant", Some(8))]
    );
    let live = rt.agent().history().to_vec();
    let numbers = rt.hooks().numbers_of(&live);
    assert_eq!(file_numbers(&fs, &rt).await, numbers);

    let id = rt.session_id();
    drop(rt);
    let mut back = built(fs.clone(), &model, Resume::Id(id)).await;
    assert_eq!(back.agent().history(), live.as_slice());
    assert_eq!(back.hooks().numbers_of(&live), numbers);
    assert_eq!(back.rewind(&back.session_id(), 7).await.unwrap(), 7);
    assert_eq!(
        turn(&mut back, "fifth").await,
        [("user", Some(9)), ("assistant", Some(10))]
    );
}
