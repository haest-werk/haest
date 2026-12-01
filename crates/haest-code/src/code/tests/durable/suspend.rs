//! A program whose turn is suspended: when its call stays open for a
//! resume to run it again, and what a call the stop cut off leaves on
//! record.

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{
    ToolRef,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{
    stand_ins::{Log, Step, Sub, count},
    suspended_then_resumed,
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
/// works until its context is cancelled, then answers that it was stopped.
struct Cut {
    log: Log,
    hang: Arc<Notify>,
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
    fn runs_together(&self) -> bool {
        true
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
        Ok(ToolOutput::error("stopped"))
    }
}

/// A call the stop cut off answers its stop with an error: its record does
/// not say it failed (which would run it again as a call refused before it
/// started), it says the call may have run.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_the_stop_cut_off_is_on_record_as_may_have_run_not_as_failed() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Cut {
        log: log.clone(),
        hang: hung.clone(),
    })];
    let code = "await tools.Cut({}); return 'done'";
    let answer = suspended_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("may have run"), "{told}");
    assert_eq!(count(&log, "Cut"), 1, "not run again: {log:?}");
}
