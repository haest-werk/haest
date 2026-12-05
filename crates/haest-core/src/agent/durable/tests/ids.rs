//! A provider that repeats call ids (`call_0` in every answer): in a durable
//! run each call still gets its own id, so its records and effect key are its
//! own and never another call's, and the host hears of it under that id from
//! its start on.

use serde_json::json;

use super::*;
use crate::{
    messages::ToolCall,
    run::{RecordError, ToolRecord},
    testing::{text_answer, tool_answer},
    tool::ResumeCall,
};

/// Records its input before it runs; `hang` in the input stops before the
/// record. On resume it keeps the records it was handed.
struct Noter {
    hung: Arc<Notify>,
    handed: Arc<Mutex<Vec<Vec<Value>>>>,
}

#[async_trait]
impl Tool for Noter {
    fn name(&self) -> &str {
        "Note"
    }
    fn description(&self) -> String {
        "Note".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.note"
    }
    fn on_resume_call(
        &self,
        _: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let states = records.iter().map(|r| r.state.clone()).collect();
        self.handed.lock().unwrap().push(states);
        Ok(ResumeCall::Report)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if input.contains_key("hang") {
            self.hung.notify_one();
            std::future::pending::<()>().await;
        }
        ctx.record(&input).await.unwrap();
        Ok(ToolOutput::text("noted"))
    }
}

/// The calls' ids as `pick` finds them in `events`, in order.
fn ids<'e>(events: &'e [LoopEvent], pick: impl Fn(&'e LoopEvent) -> Vec<&'e str>) -> Vec<&'e str> {
    events.iter().flat_map(pick).collect()
}

/// A host hears of each call under the id it ends under: the id a repeated
/// one is given is what its start streams, not the provider's, so the
/// start, the answer and the result name one call. Two calls of one answer
/// under one id each get their own too.
#[tokio::test]
async fn a_repeated_call_id_streams_as_the_id_the_call_is_given() {
    let log = Log::default();
    let p = ScriptedProvider::new([
        tool_answer(&[("call_0", "A", json!({}))]),
        tool_answer(&[("call_0", "A", json!({})), ("call_0", "A", json!({}))]),
        text_answer("done"),
    ]);
    let tools = [Probe::new("A", true, &log).arc()];
    let (mut agent, _) = durable(&p, &MemoryRunStore::new(), &tools, None);
    let mut events = Vec::new();
    let key = RunKey::new("job");
    agent.run_durable(&key, "go", &mut events).await.unwrap();

    let started = ids(&events, |e| match e {
        LoopEvent::ToolCallStart { id, .. } => vec![id.as_str()],
        _ => Vec::new(),
    });
    let answered = ids(&events, |e| match e {
        LoopEvent::Assistant { message } => message.tool_calls().map(|c| c.id.as_str()).collect(),
        _ => Vec::new(),
    });
    let results = ids(&events, |e| match e {
        LoopEvent::ToolResult { call, .. } => vec![call.id.as_str()],
        _ => Vec::new(),
    });
    assert_eq!(started, answered);
    assert_eq!(started, results);
    let own: std::collections::HashSet<&str> = started.iter().copied().collect();
    assert_eq!(own.len(), 3, "each call its own id: {started:?}");
}

#[tokio::test]
async fn a_call_is_handed_only_its_own_records_when_the_provider_repeats_ids() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let hung = Arc::new(Notify::new());
    let handed = Arc::new(Mutex::new(Vec::new()));
    let tool = || {
        ToolRef::new(Noter {
            hung: hung.clone(),
            handed: handed.clone(),
        })
    };
    let p = ScriptedProvider::new([
        tool_answer(&[("call_0", "Note", json!({"did": "the first job"}))]),
        tool_answer(&[("call_0", "Note", json!({"hang": true}))]),
    ]);
    let (mut agent, _) = durable(&p, &store, &[tool()], None);
    kill_when(&hung, agent.run_durable(&key, "go", &mut no_events())).await;
    let ids: Vec<String> = (agent.history().iter())
        .filter_map(|m| match m {
            Message::Assistant(a) => Some(a.tool_calls().map(|c| c.id.clone())),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "each call its own id");
    drop(agent);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let (mut agent, _) = durable(&p2, &store, &[tool()], None);
    agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    let handed = handed.lock().unwrap().clone();
    assert_eq!(
        handed,
        [Vec::<Value>::new()],
        "the cut-off call recorded nothing"
    );
    // The model reads each result under its own call.
    let sent: Vec<String> = results_sent(&p2, 0)
        .into_iter()
        .map(|r| r.tool_call_id)
        .collect();
    assert_eq!(sent, ids);
}
