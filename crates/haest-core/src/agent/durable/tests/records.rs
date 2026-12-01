//! A tool's own records ([`ToolContext::record`]): written ahead of the
//! effect, handed back to the tool when a resumed run finds its call cut
//! off, reported when the tool cannot read them, and nothing at all outside
//! a durable run.

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::*;
use crate::{
    messages::{StopReason, ToolCall},
    run::{RecordError, ToolRecord},
    session::INTERRUPTED,
    testing::{text_answer, tool_answer},
    tool::ResumeCall,
};

/// What [`Sender`] records: the step it is at.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Step {
    sent: u32,
}

/// Sends three messages, recording each before it sends it; hangs (the
/// process dies) after the second when `hang` is set. On resume it answers
/// from its records: how far it got.
struct Sender {
    store: MemoryRunStore,
    hang: Option<Arc<Notify>>,
    /// What the store held each time a `record` returned.
    landed: Arc<Mutex<Vec<bool>>>,
    /// The records each resume was handed.
    handed: Arc<Mutex<Vec<Vec<ToolRecord>>>>,
    /// The state the resume reads them as: `Step`, or text (unreadable).
    reads_text: bool,
}

impl Sender {
    fn new(store: &MemoryRunStore) -> Self {
        Self {
            store: store.clone(),
            hang: None,
            landed: Arc::default(),
            handed: Arc::default(),
            reads_text: false,
        }
    }
}

#[async_trait]
impl Tool for Sender {
    fn name(&self) -> &str {
        "Send"
    }
    fn description(&self) -> String {
        "Send three messages.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.send"
    }
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        self.handed.lock().unwrap().push(records.to_vec());
        let Some(last) = records.last() else {
            return Ok(ResumeCall::Report);
        };
        if self.reads_text {
            let text: String = last.read()?;
            return Ok(ResumeCall::Answer(ToolOutput::text(text)));
        }
        let step: Step = last.read()?;
        let told = format!("{} of 3 sent before the stop; the rest were not", step.sent);
        Ok(ResumeCall::Answer(ToolOutput::text(told)))
    }
    async fn execute(&self, _input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        for sent in 1..=3 {
            ctx.record(&Step { sent })
                .await
                .map_err(|e| ToolError::Failed(e.to_string()))?;
            let key = RunKey::new("job");
            let lines = self.store.lines(&key);
            let there = lines
                .iter()
                .any(|l| l.contains("\"tool_state\"") && l.contains(&format!("\"sent\":{sent}")));
            self.landed.lock().unwrap().push(there);
            if sent == 2
                && let Some(signal) = &self.hang
            {
                signal.notify_one();
                std::future::pending::<()>().await;
            }
        }
        Ok(ToolOutput::text("3 of 3 sent"))
    }
}

fn send_call() -> crate::messages::AssistantMessage {
    tool_answer(&[("c1", "Send", json!({}))])
}

/// The text of the result `p`'s request `n` sent for the call.
fn result_text(p: &ScriptedProvider, n: usize) -> String {
    results_sent(p, n)[0].content.clone()
}

#[tokio::test]
async fn a_tool_gets_its_records_back_when_the_run_resumes() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let hung = Arc::new(Notify::new());
    let mut first = Sender::new(&store);
    first.hang = Some(hung.clone());
    let landed = first.landed.clone();
    let p = ScriptedProvider::new([send_call()]);
    let (mut agent, _) = durable(&p, &store, &[ToolRef::new(first)], None);
    kill_when(&hung, agent.run_durable(&key, "send", &mut no_events())).await;
    drop(agent);
    // Write-ahead: each record was in the store when `record` returned.
    assert_eq!(*landed.lock().unwrap(), [true, true]);

    let second = Sender::new(&store);
    let handed = second.handed.clone();
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let (mut agent, _) = durable(&p2, &store, &[ToolRef::new(second)], None);
    let end = agent
        .run_durable(&key, "send", &mut no_events())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);

    let handed = handed.lock().unwrap().clone();
    let [records] = handed.as_slice() else {
        panic!("asked once: {handed:?}");
    };
    let steps: Vec<Step> = records.iter().map(|r| r.read().unwrap()).collect();
    assert_eq!(steps, [Step { sent: 1 }, Step { sent: 2 }]);
    assert!(records.iter().all(|r| r.call_id == "c1"));
    assert_eq!(Some(records[0].key.clone()), Some(key.effect_key("c1")));
    assert_eq!(
        result_text(&p2, 0),
        "2 of 3 sent before the stop; the rest were not"
    );
}

#[tokio::test]
async fn a_record_the_tool_cannot_read_is_reported_and_the_run_goes_on() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let hung = Arc::new(Notify::new());
    let mut first = Sender::new(&store);
    first.hang = Some(hung.clone());
    let p = ScriptedProvider::new([send_call()]);
    let (mut agent, _) = durable(&p, &store, &[ToolRef::new(first)], None);
    kill_when(&hung, agent.run_durable(&key, "send", &mut no_events())).await;
    drop(agent);

    // A newer build of the tool reads its state as something else.
    let mut second = Sender::new(&store);
    second.reads_text = true;
    let handed = second.handed.clone();
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let (mut agent, _) = durable(&p2, &store, &[ToolRef::new(second)], None);
    let end = agent
        .run_durable(&key, "send", &mut no_events())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    // Told it was interrupted, then the error the tool's read hit.
    let last = handed.lock().unwrap()[0].last().cloned().unwrap();
    let hit = last.read::<String>().unwrap_err();
    let told = &results_sent(&p2, 0)[0];
    assert!(told.is_error);
    let said = format!("{INTERRUPTED} {}", crate::tool_batch::unreadable(&hit));
    assert_eq!(told.content, said);
    assert!(said.contains("c1"), "the error names the call: {said}");
}

/// Records where it is, then hangs on its first run; looked up on resume,
/// it answers from the records its context hands back.
struct Looker {
    hang: Arc<Notify>,
    first: AtomicBool,
}

#[async_trait]
impl Tool for Looker {
    fn name(&self) -> &str {
        "Look"
    }
    fn description(&self) -> String {
        "Start a remote job.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.look"
    }
    fn on_resume(&self) -> OnResume {
        OnResume::Lookup
    }
    async fn execute(&self, _input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if !ctx.resumed() {
            assert!(ctx.resumed_records().is_empty(), "a first run has none");
            ctx.record(&Step { sent: 7 })
                .await
                .map_err(|e| ToolError::Failed(e.to_string()))?;
            self.first.store(true, Ordering::SeqCst);
            self.hang.notify_one();
            std::future::pending::<()>().await;
        }
        let steps: Vec<Step> = (ctx.resumed_records().iter())
            .map(|r| r.read().unwrap())
            .collect();
        Ok(ToolOutput::text(format!("looked up: {steps:?}")))
    }
}

#[tokio::test]
async fn a_call_run_again_on_resume_gets_the_records_it_wrote() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let hung = Arc::new(Notify::new());
    let tool = || Looker {
        hang: hung.clone(),
        first: AtomicBool::new(false),
    };
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Look", json!({}))])]);
    let (mut agent, _) = durable(&p, &store, &[ToolRef::new(tool())], None);
    kill_when(&hung, agent.run_durable(&key, "look", &mut no_events())).await;
    drop(agent);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let (mut agent, _) = durable(&p2, &store, &[ToolRef::new(tool())], None);
    let end = agent
        .run_durable(&key, "look", &mut no_events())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(result_text(&p2, 0), "looked up: [Step { sent: 7 }]");
}

#[tokio::test]
async fn outside_a_durable_run_a_call_records_nothing_and_runs_as_before() {
    let store = MemoryRunStore::new();
    let tool = Sender::new(&store);
    let landed = tool.landed.clone();
    let p = ScriptedProvider::new([send_call(), text_answer("ok")]);
    // The agent has a run store, but runs a plain turn.
    let (mut agent, _) = durable(&p, &store, &[ToolRef::new(tool)], None);
    let end = agent.run("send", &mut no_events()).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(*landed.lock().unwrap(), [false, false, false]);
    assert!(store.lines(&RunKey::new("job")).is_empty());
    assert_eq!(result_text(&p, 1), "3 of 3 sent");

    let ctx = ToolContext::new("/", crate::ShutWorkspace).with_tool_call_id("c1");
    assert!(!ctx.recorder().is_on());
}
