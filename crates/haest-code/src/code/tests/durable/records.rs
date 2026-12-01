//! What a program records of its inner calls, and the answer a resume
//! gives from those records to a program it does not run again.

use std::sync::Arc;

use haest_core::{
    LoopEvent, StopReason, ToolRef,
    run::{MemoryRunStore, RunKey},
    testing::{ScriptedProvider, text_answer},
};
use tokio::sync::Notify;

use super::{
    agent, code_answer, code_result, kill_when, program,
    stand_ins::{Log, Step},
};

#[tokio::test]
async fn a_cut_off_program_that_may_write_is_answered_from_its_records() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Step::new("Send", false, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Note({ text: 'first' }); await tools.Send({}); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);
    assert_eq!(*log.lock().unwrap(), ["Look", "Note", "Send"]);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(
        *log.lock().unwrap(),
        ["Look", "Note", "Send"],
        "the program is not run again"
    );
    // Each call once, in order, under how it fared: Look and Note finished,
    // Send may have run.
    let told = code_result(&p2);
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(
        code_answer(&p2).is_error,
        "the program did not finish: {told}"
    );
    let (finished, started) = (at("finished"), at("may have run"));
    assert!(finished < at("- Look {} (ok)") && at("- Look") < at("- Note {text} (ok)"));
    assert!(at("- Note") < started && started < at("- Send {}"));
    assert!(!told.contains("Send {} ("), "Send has no flag: {told}");
}

#[tokio::test]
async fn a_cut_off_program_over_read_only_tools_runs_again_on_resume() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Scan", true, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Scan({}); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(*log.lock().unwrap(), ["Look", "Scan", "Look", "Scan"]);
    assert!(code_result(&p2).contains("→ done"), "{}", code_result(&p2));
    // Nothing was recorded for it: it only reads.
    assert!(
        !store.lines(&key).iter().any(|l| l.contains("tool_state")),
        "{:?}",
        store.lines(&key)
    );
}

/// Calls that run side by side (subagents) are still calls with side
/// effects: each is on record before it starts, so the resumed model is
/// told the one cut off may have run.
#[tokio::test]
async fn calls_that_run_together_are_on_record_before_they_start() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(
        Step::new("Fan", false, &log).together(2, &hung),
    )];
    let code =
        "await Promise.all([tools.Fan({ text: 'a' }), tools.Fan({ text: 'b' })]); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    // Both run while neither has ended: one waiting for the other never gets here.
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        kill_when(&mut first, &key, &hung),
    )
    .await
    .expect("the two calls ran together");
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    let told = code_result(&p2);
    assert!(told.contains("may have run"), "{told}");
    assert!(told.contains("- Fan {text}"), "{told}");
    assert_eq!(log.lock().unwrap().len(), 2, "not run again");
}

/// What a program hands its inner calls may be a secret it worked out (a
/// token read from a file): their records keep the tool and its inputs'
/// names, never a value, and the answer on resume lists them so.
#[tokio::test]
async fn a_cut_off_programs_records_keep_no_input_value() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Step::new("Send", false, &log).hangs(&hung)),
    ];
    // The value is worked out at run time: the program's text never holds it.
    let code = "const t = ['sk', 'live', 'Zq9'].join('-'); await tools.Note({ text: t }); await tools.Send({ text: t }); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);
    let secret = "sk-live-Zq9";
    let lines = store.lines(&key);
    assert!(lines.iter().any(|l| l.contains("tool_state")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains(secret)), "{lines:#?}");

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    let told = code_result(&p2);
    assert!(!told.contains(secret), "{told}");
    assert!(
        told.contains("Note {text}") && told.contains("Send {text}"),
        "{told}"
    );
}
