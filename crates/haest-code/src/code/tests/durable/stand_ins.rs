//! The tools the durable tests run programs over: a step that logs
//! ([`Step`]), a subagent stand-in that keeps records of its own ([`Sub`]),
//! and a read that answers from a list ([`Flag`]).

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use haest_core::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput};
use serde_json::{Value, json};
use tokio::sync::Notify;

pub(super) type Log = Arc<Mutex<Vec<String>>>;

/// A tool that logs each run; one that `hangs` never returns from its
/// first run (the process dies there).
pub(super) struct Step {
    name: &'static str,
    read_only: bool,
    /// Its calls run together though it is not read-only; with Some(n),
    /// every call hangs, and the one that makes the log n long says so.
    together: Option<usize>,
    log: Log,
    hang: Option<Arc<Notify>>,
    hung: AtomicBool,
}

impl Step {
    pub(super) fn new(name: &'static str, read_only: bool, log: &Log) -> Self {
        Self {
            name,
            read_only,
            together: None,
            log: log.clone(),
            hang: None,
            hung: AtomicBool::new(false),
        }
    }

    pub(super) fn hangs(mut self, signal: &Arc<Notify>) -> Self {
        self.hang = Some(signal.clone());
        self
    }

    /// Its calls run together, and each hangs: `signal` once `n` have run.
    pub(super) fn together(mut self, n: usize, signal: &Arc<Notify>) -> Self {
        self.together = Some(n);
        self.hang = Some(signal.clone());
        self
    }
}

#[async_trait]
impl Tool for Step {
    fn name(&self) -> &str {
        self.name
    }
    fn kind(&self) -> &str {
        "test.step"
    }
    fn description(&self) -> String {
        self.name.into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"text": {"type": "string"}}})
    }
    fn read_only(&self) -> bool {
        self.read_only
    }
    fn runs_together(&self) -> bool {
        self.together.is_some() || self.read_only
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let ran = {
            let mut log = self.log.lock().unwrap();
            log.push(self.name.into());
            log.len()
        };
        if let (Some(n), Some(signal)) = (self.together, &self.hang) {
            if ran == n {
                signal.notify_one();
            }
            std::future::pending::<()>().await;
        }
        if let Some(signal) = &self.hang
            && !self.hung.swap(true, Ordering::SeqCst)
        {
            signal.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(ToolOutput::text(format!("{} ok", self.name)))
    }
}

/// What [`Sub`] records in its own durable context, as a subagent's call does.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "sub", rename_all = "snake_case")]
enum SubRecord {
    Started,
    Done { answer: String },
}

/// A subagent stand-in: it has side effects and runs beside the others,
/// and records in its own durable context (its call's id is its number in
/// the program): `started` before it works, `done` with its answer after.
/// On resume its call is answered from a `done` (it does not work again),
/// goes on after a `started` ([`ResumeCall::Lookup`]), and is reported with
/// neither. Its first call whose text starts with `slow` hangs once `wait`
/// others are done (the process dies there). It logs `work:<text>` each
/// time it works, `on:<text>` when it goes on, `done:<text>` when done.
pub(super) struct Sub {
    log: Log,
    wait: usize,
    hang: Arc<Notify>,
    hung: AtomicBool,
}

impl Sub {
    pub(super) fn new(log: &Log, wait: usize, hang: &Arc<Notify>) -> Self {
        Self {
            log: log.clone(),
            wait,
            hang: hang.clone(),
            hung: AtomicBool::new(false),
        }
    }

    fn logged(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }

    fn done(&self) -> usize {
        let log = self.log.lock().unwrap();
        log.iter().filter(|l| l.starts_with("done:")).count()
    }
}

#[async_trait]
impl Tool for Sub {
    fn name(&self) -> &str {
        "Sub"
    }
    fn kind(&self) -> &str {
        "test.sub"
    }
    fn description(&self) -> String {
        "Sub".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"text": {"type": "string"}}})
    }
    fn runs_together(&self) -> bool {
        true
    }
    fn on_resume_call(
        &self,
        _: &haest_core::messages::ToolCall,
        records: &[haest_core::run::ToolRecord],
    ) -> Result<haest_core::tool::ResumeCall, haest_core::run::RecordError> {
        use haest_core::tool::ResumeCall;
        let mut how = ResumeCall::Report;
        for record in records {
            how = match record.read::<SubRecord>()? {
                SubRecord::Started => ResumeCall::Lookup,
                SubRecord::Done { answer } => ResumeCall::Answer(ToolOutput::text(answer)),
            };
        }
        Ok(how)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let text = input["text"].as_str().unwrap_or_default().to_string();
        // Refused before it starts anything, as a subagent over the cap is:
        // nothing of its own is on record.
        if text.starts_with("bad") {
            self.logged(format!("refused:{text}"));
            return Err(ToolError::Input("over the cap".into()));
        }
        let record = ctx.recorder();
        assert!(record.is_on(), "a subagent's call is in the durable run");
        if ctx.resumed_records().is_empty() {
            record.record(&SubRecord::Started).await.unwrap();
        } else {
            self.logged(format!("on:{text}"));
        }
        self.logged(format!("work:{text}"));
        if text.starts_with("late") {
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        }
        if text.starts_with("slow") && !self.hung.swap(true, Ordering::SeqCst) {
            while self.done() < self.wait {
                tokio::time::sleep(std::time::Duration::from_millis(2)).await;
            }
            self.hang.notify_one();
            std::future::pending::<()>().await;
        }
        let answer = format!("answer:{text}");
        let done = SubRecord::Done {
            answer: answer.clone(),
        };
        record.record(&done).await.unwrap();
        self.logged(format!("done:{text}"));
        Ok(ToolOutput::text(answer))
    }
}

/// A read whose answer is the next of `said`, one per call.
pub(super) struct Flag(pub(super) Mutex<Vec<&'static str>>);

#[async_trait]
impl Tool for Flag {
    fn name(&self) -> &str {
        "Flag"
    }
    fn kind(&self) -> &str {
        "test.flag"
    }
    fn description(&self) -> String {
        "Flag".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(self.0.lock().unwrap().remove(0)))
    }
}

/// A call beside the others that keeps no record of its own and ends at
/// once (a message sent, a subagent stopped): on resume it can only be
/// reported, or with `again` it runs again. It logs `done:<name>`.
pub(super) struct Aside {
    pub(super) name: &'static str,
    pub(super) again: bool,
    pub(super) log: Log,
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

/// A read that answers at once the first time, and every time after works
/// until its context is cancelled.
#[derive(Default)]
pub(super) struct Stall(AtomicBool);

#[async_trait]
impl Tool for Stall {
    fn name(&self) -> &str {
        "Stall"
    }
    fn kind(&self) -> &str {
        "test.stall"
    }
    fn description(&self) -> String {
        "Stall".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn read_only(&self) -> bool {
        true
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if self.0.swap(true, Ordering::SeqCst) {
            ctx.cancel().cancelled().await;
        }
        Ok(ToolOutput::text("read"))
    }
}

pub(super) fn count(log: &Log, line: &str) -> usize {
    log.lock().unwrap().iter().filter(|l| *l == line).count()
}
