//! A cut-off program run again on resume: which calls it makes again,
//! which it answers from their records, and where it stops.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{
    LoopEvent, StopReason, ToolRef,
    run::{MemoryRunStore, RunKey},
    testing::{ScriptedProvider, text_answer},
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{
    agent, call_killed_then_resumed, code_answer, code_result, kill_when, killed_then_resumed,
    own_lines, program,
    stand_ins::{Flag, Log, Stall, Step, Sub, count},
};

/// A program of subagents cut off runs again on resume, from the start:
/// the ones that finished answer from their records and are not asked
/// again, the one cut off goes on from where it was, and the program
/// returns as if nothing had stopped it.
#[tokio::test]
async fn a_resumed_program_of_subagents_asks_none_that_finished_again() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung))];
    let code = "const r = await Promise.all(['a', 'b', 'slow'].map((text) => tools.Sub({ text }))); return r.join('|')";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    let killed = kill_when(&mut first, &key, &hung);
    tokio::time::timeout(std::time::Duration::from_secs(10), killed)
        .await
        .expect("the three ran together");
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let told = code_result(&p2);
    assert!(!code_answer(&p2).is_error, "{told}");
    assert!(told.contains("answer:a|answer:b|answer:slow"), "{told}");
    let log = &log;
    assert_eq!(
        (count(log, "work:a"), count(log, "work:b")),
        (1, 1),
        "{log:?}"
    );
    assert_eq!(count(log, "on:slow"), 1, "the one cut off goes on: {log:?}");
}

/// A call beside the others is matched by its tool and input, not by its
/// place: a resumed program that makes one with another input makes a new
/// call, and its result says which call on record it did not make again.
#[tokio::test]
async fn a_resumed_program_whose_call_differs_makes_a_new_one_and_says_what_it_left() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let code = "const f = await tools.Flag({}); await tools.Sub({ text: 'a' }); return await tools.Sub({ text: 'slow-' + f })";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ answer:slow-y"), "{told}");
    let own = own_lines(told);
    assert!(
        own.contains("did not make again 1 call(s)") && own.contains("Sub {text} (may have run)"),
        "{told}"
    );
    let log = &log;
    assert_eq!(count(log, "work:a"), 1, "answered from its record: {log:?}");
    assert_eq!(count(log, "work:slow-y"), 1, "a new call: {log:?}");
}

/// A replay that never reaches a call with side effects it had made
/// finishes, and says so after the fence: the call's tool, its inputs'
/// names, and how it fared. Nothing is said when it made them all again.
#[tokio::test]
async fn a_replay_that_never_makes_a_recorded_call_again_says_so() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let code = "const f = await tools.Flag({}); await tools.Sub({ text: 'a' }); if (f === 'x') { await tools.Sub({ text: 'slow' }); } return 'done ' + f";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ done y"), "{told}");
    let own = own_lines(told);
    assert!(
        own.contains("did not make again 1 call(s)") && own.contains("Sub {text} (may have run)"),
        "{told}"
    );
    let resumed = own.lines().find(|l| l.starts_with("[resumed:")).unwrap();
    assert!(!resumed.contains("Flag"), "a read is not named: {told}");

    // The same program going the same way: nothing to say.
    let log = Log::default();
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "x"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let answer = killed_then_resumed(&steps, code, &hung).await;
    assert!(answer.content.contains("→ done x"), "{}", answer.content);
    assert!(
        !answer.content.contains("did not make again"),
        "{}",
        answer.content
    );
}

/// A replay that is itself cut off (here by its deadline) before it gets
/// to a call it had made has not gone another way: it says it was stopped,
/// and does not say it "did not make again" a call it never reached.
#[tokio::test]
async fn a_replay_that_was_cut_off_does_not_say_what_it_did_not_make_again() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Stall::default()),
        ToolRef::new(Sub::new(&log, 0, &hung)),
    ];
    let code = "await tools.Stall({}); return await tools.Sub({ text: 'slow' })";
    let input = json!({"code": code, "timeout": 1000});
    let answer = call_killed_then_resumed(&steps, input, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    let own = own_lines(told);
    assert!(own.contains("[stopped:"), "{told}");
    assert!(!told.contains("[resumed:"), "{told}");
    assert_eq!(count(&log, "on:slow"), 0, "it never got there: {log:?}");
}

/// One call of a fan-out refused before it started (a subagent over the
/// cap: it failed at once and recorded nothing of its own) does not stop
/// the replay: it runs as a new call, and the rest replay.
#[tokio::test]
async fn a_call_refused_before_it_started_runs_again_on_replay() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 1, &hung))];
    let code = "const r = await Promise.allSettled(['a', 'bad', 'slow'].map((text) => tools.Sub({ text }))); return r.map((x) => x.status).join('|')";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ fulfilled|rejected|fulfilled"), "{told}");
    assert!(!told.contains("did not make again"), "{told}");
    let log = &log;
    assert_eq!(count(log, "refused:bad"), 2, "asked again: {log:?}");
    assert_eq!(count(log, "work:a"), 1, "{log:?}");
    assert_eq!(count(log, "on:slow"), 1, "{log:?}");
}

/// A pipeline (each item: one subagent, then another over its answer)
/// replays whatever order its steps finish in: the second steps were made
/// in one order before the stop and come in the other on replay, and each
/// still finds its own record.
#[tokio::test]
async fn a_replayed_pipeline_matches_its_calls_whatever_order_they_come_in() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    // The first `slow` call hangs once three calls are done: `b`, the late
    // one, and the late one's second step.
    let steps = [ToolRef::new(Sub::new(&log, 3, &hung))];
    let code = "const r = await Promise.all(['late', 'b'].map(async (t) => { const x = await tools.Sub({ text: t }); return tools.Sub({ text: 'slow-' + x }) })); return r.join('|')";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(
        told.contains("→ answer:slow-answer:late|answer:slow-answer:b"),
        "{told}"
    );
    assert!(!told.contains("did not make again"), "{told}");
    let log = &log;
    for once in ["work:late", "work:b", "work:slow-answer:late"] {
        assert_eq!(count(log, once), 1, "{once}: {log:?}");
    }
    assert_eq!(count(log, "on:slow-answer:b"), 1, "it goes on: {log:?}");
}

/// A call beside the others that keeps no record of its own and ends at
/// once (a message sent, a subagent stopped): on resume it can only be
/// reported, or with `again` it runs again. It logs `done:<name>`.
struct Aside {
    name: &'static str,
    again: bool,
    log: Log,
}

#[async_trait]
impl Tool for Aside {
    fn name(&self) -> &str {
        self.name
    }
    fn kind(&self) -> &str {
        "test.aside"
    }
    fn description(&self) -> String {
        self.name.into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"text": {"type": "string"}}})
    }
    fn runs_together(&self) -> bool {
        true
    }
    fn on_resume(&self) -> haest_core::tool::OnResume {
        if self.again {
            haest_core::tool::OnResume::Rerun
        } else {
            haest_core::tool::OnResume::Report
        }
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.log.lock().unwrap().push(format!("done:{}", self.name));
        Ok(ToolOutput::text("ok"))
    }
}

/// A program that made a call beside the others which its tool can only
/// report on resume (a message sent: it must not be sent again) is not run
/// again at all: it is answered from its records before anything goes on,
/// so no subagent it had running starts work the stop then cuts. With a
/// tool that runs such a call again (stopping a subagent twice is
/// harmless) the program is replayed.
#[tokio::test]
async fn a_program_with_a_call_that_cannot_be_made_again_is_answered_before_anything_goes_on() {
    let code = |aside: &str| {
        format!(
            "const slow = tools.Sub({{ text: 'slow' }}); await tools.Sub({{ text: 'a' }}); await tools.{aside}({{ text: 'hi' }}); return await slow"
        )
    };
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let aside = |name, again| {
        let log = log.clone();
        ToolRef::new(Aside { name, again, log })
    };
    // The slow call hangs once `a` and the call aside are done.
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung)), aside("Tell", false)];
    let answer = killed_then_resumed(&steps, &code("Tell"), &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("- Tell {text} (ok)"), "{told}");
    assert!(!told.contains("ran again from the start"), "{told}");
    assert_eq!(count(&log, "on:slow"), 0, "nothing goes on: {log:?}");
    assert_eq!(count(&log, "done:Tell"), 1, "not made again: {log:?}");

    let log = Log::default();
    let aside = |name, again| {
        let log = log.clone();
        ToolRef::new(Aside { name, again, log })
    };
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung)), aside("Halt", true)];
    let answer = killed_then_resumed(&steps, &code("Halt"), &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ answer:slow"), "{told}");
    assert_eq!(count(&log, "on:slow"), 1, "{log:?}");
    assert_eq!(count(&log, "done:Halt"), 2, "made again: {log:?}");
    assert_eq!(count(&log, "work:a"), 1, "{log:?}");
}

/// A call with side effects that does not run beside the others keeps the
/// old rule: made before the program has made again every call with side
/// effects on record, the program went another way, and stops there.
#[tokio::test]
async fn a_replayed_program_that_writes_before_its_recorded_calls_stops_there() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Sub::new(&log, 0, &hung)),
    ];
    let code = "const f = await tools.Flag({}); if (f === 'y') { await tools.Note({ text: 'n' }); } await tools.Sub({ text: 'slow' }); return 'done'";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("ran again from the start"), "{told}");
    assert!(told.contains("it was stopped there"), "{told}");
    assert!(told.contains("Note"), "{told}");
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(at("may have run") < told.rfind("- Sub {text}").unwrap());
    let log = &log;
    assert_eq!(count(log, "Note"), 0, "the write did not run: {log:?}");
    assert_eq!(count(log, "on:slow"), 0, "{log:?}");
}
