//! A cut-off program whose records hold one a newer haest wrote, of a kind
//! this haest does not know.

use std::sync::Arc;

use haest_core::{
    LoopEvent, ToolRef,
    run::{MemoryRunStore, RunKey, RunStore, RunStoreRef},
    session::SessionRecord,
    testing::{ScriptedProvider, text_answer},
    tool::ToolContext,
};
use serde_json::json;
use tokio::sync::Notify;

use super::{
    agent, agent_behind,
    background::{all_ended, behind, in_background},
    code_answer, code_tool, kill_when, program,
    stand_ins::{Log, Step, Sub, count},
};
use crate::{
    code::resume::{NEWER, NONE_STARTED, NOT_RUN_AGAIN},
    testkit::MemWorkspace,
};

/// Adds to the Code call `c1` of the run `key` a record of a kind a newer
/// haest added.
fn add_a_newer_record(store: &MemoryRunStore, key: &RunKey) {
    store.sink(key).append(&SessionRecord::ToolState {
        t: 1,
        key: key.effect_key("c1"),
        call_id: "c1".into(),
        state: json!({"inner": "checkpoint", "n": 2, "note": "a newer haest's"}),
    });
}

/// Run `code` over `steps` until `hung` says a call hangs, kill the run
/// there, add to the Code call's records one of a kind a newer haest added,
/// and resume the run in a new agent: what the resumed model read as the
/// Code call's result, and whether it is an error.
async fn killed_with_a_newer_record(
    steps: &[ToolRef],
    code: &str,
    hung: &Notify,
) -> (String, bool) {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, steps);
    kill_when(&mut first, &key, hung).await;
    drop(first);
    add_a_newer_record(&store, &key);
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    let answer = code_answer(&p2);
    (answer.content, answer.is_error)
}

/// The record a newer haest added is left out, and the answer still says
/// what the rest of the call's records do: the calls that finished and the
/// one that may have run. The whole call's records failed to read, and the
/// model was told only that its saved state could not be read.
#[tokio::test]
async fn the_answer_still_says_what_the_records_this_haest_knows_say() {
    let (log, hung) = (Log::default(), Arc::new(Notify::new()));
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Step::new("Send", false, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Note({ text: 'first' }); await tools.Send({}); return 'done'";
    let (told, is_error) = killed_with_a_newer_record(&steps, code, &hung).await;
    assert_eq!(
        *log.lock().unwrap(),
        ["Look", "Note", "Send"],
        "not run again"
    );
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(is_error, "the program did not finish: {told}");
    assert!(at("- Note {text} (ok)") < at("may have run") && at("may have run") < at("- Send {}"));
    assert!(told.ends_with(NEWER), "that more may have run: {told}");
}

/// A program that may only read runs again on resume, but not once a
/// record a newer haest added is among its call's: that record may stand
/// for a step with side effects, which must never run twice. Nor is the
/// model told that none of its calls with side effects had started.
#[tokio::test]
async fn a_program_with_a_record_this_haest_does_not_know_is_not_run_again() {
    let (log, hung) = (Log::default(), Arc::new(Notify::new()));
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Scan", true, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Scan({}); return 'done'";
    let (told, is_error) = killed_with_a_newer_record(&steps, code, &hung).await;
    assert_eq!(*log.lock().unwrap(), ["Look", "Scan"], "run again: {told}");
    assert!(is_error, "{told}");
    assert!(told.starts_with(NOT_RUN_AGAIN), "not run again: {told}");
    assert!(
        told.ends_with(NEWER) && !told.contains(NONE_STARTED),
        "{told}"
    );
}

/// A program in the background cut off by a stop is taken on again at a
/// resume, but not once a record a newer haest added is among its call's:
/// it is cut short instead, with what the rest of its records say, and
/// none of its calls runs again.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_the_background_with_such_a_record_is_cut_short() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung))];
    let code = "const r = await Promise.all(['a', 'b', 'slow'].map((text) => tools.Sub({ text }))); return r.join('|')";
    let (first_bg, _) = behind();
    let p = ScriptedProvider::new([in_background(code), text_answer("started")]);
    let mut first = agent_behind(&p, &store, &steps, Some(&first_bg));
    first
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), hung.notified())
        .await
        .expect("the three ran");
    assert_eq!(first_bg.suspend_all(), 1);
    all_ended(&first_bg).await;
    drop(first);
    add_a_newer_record(&store, &key);

    let records = store.load(&key).await.unwrap().unwrap().records;
    let (bg, inbox) = behind();
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let at = RunStoreRef::new(store.clone());
    let adopted = code_tool(&steps, Some(&bg)).adopt(&records, &at, &ctx);
    assert_eq!(
        (adopted.running.len(), adopted.cut),
        (0, vec!["c1".to_string()])
    );
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    assert!(
        said.len() == 1 && said[0].contains("- Sub {text}"),
        "{said:?}"
    );
    assert!(said[0].contains(NEWER), "that more may have run: {said:?}");
    let again = (count(&log, "work:a"), count(&log, "on:slow"));
    assert_eq!(again, (1, 0), "run again: {log:?}");
}

/// A newer haest's kind of record is never written here: writing one fails.
#[test]
fn a_newer_haests_record_is_never_written() {
    assert!(serde_json::to_value(crate::code::resume::Inner::Newer).is_err());
}
