//! A program whose turn is suspended: when its call stays open for a
//! resume to run it again, and what a call the stop cut off leaves on
//! record.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{
    ToolRef,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{
    inner_records, own_lines,
    stand_ins::{Aside, Flag, Log, Step, Sub, count},
    suspended, suspended_then_resumed,
};

/// A suspended turn leaves a program open only when a resume would run it
/// again: a fan-out of subagents is replayed as after a kill, and a
/// program that wrote is answered where it was stopped, as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_program_stays_open_only_when_a_resume_runs_it_again() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung))];
    let fan = "const r = await Promise.all(['a', 'b', 'slow'].map((text) => tools.Sub({ text }))); return r.join('|')";
    let answer = suspended_then_resumed(&steps, fan, &hung).await;
    assert!(!answer.is_error, "{}", answer.content);
    assert!(
        answer.content.contains("answer:a|answer:b|answer:slow"),
        "{}",
        answer.content
    );
    assert_eq!(count(&log, "on:slow"), 1, "{log:?}");
    assert_eq!(count(&log, "work:a"), 1, "{log:?}");

    let log = Log::default();
    let steps = [
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Sub::new(&log, 0, &hung)),
    ];
    let wrote = "await tools.Note({ text: 'n' }); return await tools.Sub({ text: 'slow' })";
    let answer = suspended_then_resumed(&steps, wrote, &hung).await;
    assert!(answer.is_error, "{}", answer.content);
    assert!(
        answer.content.contains("[stopped: interrupted]"),
        "{}",
        answer.content
    );
    assert_eq!(count(&log, "on:slow"), 0, "not gone on with: {log:?}");
    assert_eq!(count(&log, "Note"), 1, "{log:?}");
}

/// A call beside the others that keeps no record of its own: its first run
/// works until its context is cancelled, then answers `stopped`. On resume
/// it can only be reported, or with `again` it runs again.
struct Cut {
    log: Log,
    hang: Arc<Notify>,
    stopped: ToolOutput,
    again: bool,
}

impl Cut {
    /// One that answers its stop with `stopped`, and is only reported on
    /// resume.
    fn answering(stopped: ToolOutput, log: &Log, hang: &Arc<Notify>) -> Self {
        Self {
            log: log.clone(),
            hang: hang.clone(),
            stopped,
            again: false,
        }
    }
}

/// What a subagent's untyped call answers when its member was stopped: a
/// text, not an error.
fn stopped_early() -> ToolOutput {
    ToolOutput::text("(no answer)\n\n[the agent stopped early: aborted]")
}

#[async_trait]
impl Tool for Cut {
    fn name(&self) -> &str {
        "Cut"
    }
    fn kind(&self) -> &str {
        "test.cut"
    }
    fn description(&self) -> String {
        "Cut".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn output_schema(&self) -> Option<Value> {
        let value = self.stopped.structured.is_some();
        value.then(|| json!({"type": "object"}))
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
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let first = {
            let mut log = self.log.lock().unwrap();
            log.push("Cut".into());
            log.len() == 1
        };
        if !first {
            return Ok(ToolOutput::text("Cut ok"));
        }
        self.hang.notify_one();
        ctx.cancel().cancelled().await;
        Ok(self.stopped.clone())
    }
}

/// A program that sent a message made no write, and still is not one a
/// resume runs again (the message's tool can only report it). So its call
/// is not left open: the suspend answers it where it was stopped, with
/// what it had printed, and no resume answers it from its records later.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_program_that_sent_a_message_is_answered_with_what_it_printed() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let tell = Aside {
        name: "Tell",
        again: false,
        log: log.clone(),
    };
    // The slow call hangs once the message is sent.
    let steps = [ToolRef::new(Sub::new(&log, 1, &hung)), ToolRef::new(tell)];
    let code = "console.log('batch 1: the answers so far'); await tools.Tell({ text: 'hi' }); return await tools.Sub({ text: 'slow' })";
    let answer = suspended_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("batch 1: the answers so far"), "{told}");
    assert!(own_lines(told).contains("[stopped: interrupted]"), "{told}");
    assert!(!told.contains("it is not run again"), "{told}");
    assert_eq!(count(&log, "on:slow"), 0, "not gone on with: {log:?}");
    assert_eq!(count(&log, "done:Tell"), 1, "sent once: {log:?}");
}

/// The same for a program whose one call the stop cut off, of a tool that
/// keeps no record and can only report it on resume: the question a resume
/// asks of its records is asked at the suspend, and the answer is no.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_program_whose_cut_off_call_can_only_be_reported_is_answered_there() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let cut = Cut::answering(ToolOutput::error("stopped"), &log, &hung);
    let steps = [ToolRef::new(cut)];
    let code = "console.log('so far'); await tools.Cut({}); return 'done'";
    let answer = suspended_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("so far"), "{told}");
    assert!(own_lines(told).contains("[stopped: interrupted]"), "{told}");
    assert_eq!(count(&log, "Cut"), 1, "not run again: {log:?}");
}

/// A call the stop cut off may have run whatever it answered its stop
/// with: a text (as a subagent's untyped call does) or a value, as well as
/// an error. Its start is on record and no end, so nothing later reads it
/// as finished, or as failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_the_stop_cut_off_has_no_end_on_record_whatever_it_answered() {
    let value = ToolOutput::text("{}").with_structured(json!({"done": false}));
    for stopped in [ToolOutput::error("stopped"), stopped_early(), value] {
        let said = stopped.content.clone();
        let hung = Arc::new(Notify::new());
        let steps = [ToolRef::new(Cut::answering(
            stopped,
            &Log::default(),
            &hung,
        ))];
        let code = "await tools.Cut({}); return 'done'";
        let (store, key) = suspended(&steps, code, &hung).await;
        let records = inner_records(&store, &key);
        assert_eq!(records, ["start Cut"], "it answered {said:?}");
    }
}

/// So a replay that never makes that call again names it as one that may
/// have run, not as one that finished ok.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_off_call_a_replay_never_makes_again_is_named_as_may_have_run() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let cut = Cut {
        again: true,
        ..Cut::answering(stopped_early(), &log, &hung)
    };
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(cut),
    ];
    let code = "const f = await tools.Flag({}); if (f === 'x') { await tools.Cut({}); } return 'done ' + f";
    let answer = suspended_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(told.contains("→ done y"), "{told}");
    let own = own_lines(told);
    assert!(own.contains("Cut {} (may have run)"), "{told}");
    assert!(!own.contains("(ok)"), "{told}");
    assert_eq!(count(&log, "Cut"), 1, "not made again: {log:?}");
}
