//! A rewind whose flush reports an error: what the conversation holds
//! afterwards, and what the reply says, match what the session file holds.

use haest_core::{
    now_ms,
    session::{EffortChange, SessionRecord},
};

use super::{faulty::Faulty, *};

/// Two turns on `disk`: messages 1 to 4.
async fn two_turns(disk: &Arc<Faulty>, model: &ScriptedProvider) -> Runtime<Recorded> {
    let mut rt = built(disk.clone(), model, Resume::New).await;
    turn(&mut rt, "first").await;
    turn(&mut rt, "second").await;
    rt
}

/// Another record, queued while the rewind was being made, failed; the
/// rewind's own landed. The flush reports that error, but the cut is in
/// the file, so it is in memory too, and the reply says it was made.
#[tokio::test]
async fn another_records_failure_does_not_undo_a_rewind_that_landed() {
    let model =
        ScriptedProvider::new([text_answer("one"), text_answer("two"), text_answer("three")]);
    let disk = Faulty::new();
    let mut rt = two_turns(&disk, &model).await;
    let hooks = rt.hooks().clone();
    disk.on_next_read(move || {
        hooks.append(&SessionRecord::Config {
            t: now_ms(),
            model_spec: None,
            effort: EffortChange::Unchanged,
        });
    });
    disk.refuse(Some(r#""type":"config""#));

    let cut = rt.rewind(&rt.session_id(), 2).await;
    disk.refuse(None);
    assert_eq!(cut.unwrap(), 2);
    assert_eq!(texts(rt.agent().history()), ["first", "one"]);
    let file = file_text(&disk.mem, &rt).await;
    assert_eq!(texts(&replay(&file).messages), ["first", "one"]);
    turn(&mut rt, "third").await;
    let sent = model.requests().last().unwrap().messages.clone();
    assert_eq!(texts(&sent), ["first", "one", "third"]);
}

/// The rewind's own record did not land: nothing is cut, in memory or in
/// the file, and the reply says so.
#[tokio::test]
async fn a_rewind_that_did_not_land_cuts_nothing() {
    let model =
        ScriptedProvider::new([text_answer("one"), text_answer("two"), text_answer("three")]);
    let disk = Faulty::new();
    let mut rt = two_turns(&disk, &model).await;
    disk.refuse(Some(r#""type":"rewind""#));

    let refused = rt.rewind(&rt.session_id(), 2).await;
    disk.refuse(None);
    assert!(
        matches!(refused, Err(RewindError::Write { .. })),
        "{refused:?}"
    );
    let all = ["first", "one", "second", "two"];
    assert_eq!(texts(rt.agent().history()), all);
    assert_eq!(
        texts(&replay(&file_text(&disk.mem, &rt).await).messages),
        all
    );
    assert_eq!(
        turn(&mut rt, "third").await,
        [("user", Some(5)), ("assistant", Some(6))]
    );
}
