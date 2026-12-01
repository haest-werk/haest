//! A call that makes calls of its own (a Code program's): each inner call
//! records in its caller's run under its own id, `<call id>.<n>`
//! ([`ToolContext::with_durable_run_of`]), and a resumed run hands the
//! caller its own records and its inner calls', never another call's.

use serde_json::json;

use super::*;
use crate::{
    messages::ToolCall,
    run::{RecordError, ToolRecord},
    testing::{text_answer, tool_answer},
    tool::ResumeCall,
};

/// Records `{"own": ..}`, then, for each of `inner`, an inner call
/// `<id>.<n>` that records `{"inner": n}`; `hang` stops it after. On resume
/// it keeps what it was handed, as (call id, state).
struct Caller {
    hung: Arc<Notify>,
    handed: Arc<Mutex<Vec<(String, Value)>>>,
}

#[async_trait]
impl Tool for Caller {
    fn name(&self) -> &str {
        "Caller"
    }
    fn description(&self) -> String {
        "Caller".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.caller"
    }
    fn on_resume_call(
        &self,
        _: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let mut handed = self.handed.lock().unwrap();
        handed.extend(records.iter().map(|r| (r.call_id.clone(), r.state.clone())));
        Ok(ResumeCall::Report)
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        ctx.record(&json!({"own": input["n"]})).await.unwrap();
        let id = ctx.tool_call_id().unwrap_or_default().to_string();
        for n in 1..=input["n"].as_u64().unwrap_or(0) {
            let inner = ToolContext::new(ctx.cwd(), ctx.workspace().clone())
                .with_durable_run_of(ctx)
                .with_tool_call_id(format!("{id}.{n}"));
            assert_eq!(inner.run_key(), ctx.run_key());
            inner.record(&json!({"inner": n})).await.unwrap();
        }
        if input.contains_key("hang") {
            self.hung.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(ToolOutput::text("called"))
    }
}

#[tokio::test]
async fn a_resumed_call_is_handed_its_inner_calls_records_too() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let hung = Arc::new(Notify::new());
    let handed = Arc::new(Mutex::new(Vec::new()));
    let tool = || {
        ToolRef::new(Caller {
            hung: hung.clone(),
            handed: handed.clone(),
        })
    };
    let p = ScriptedProvider::new([
        // A finished call's inner records are not the cut-off one's.
        tool_answer(&[("a", "Caller", json!({"n": 1}))]),
        tool_answer(&[("b", "Caller", json!({"n": 2, "hang": true}))]),
    ]);
    let (mut agent, _) = durable(&p, &store, &[tool()], None);
    kill_when(&hung, agent.run_durable(&key, "go", &mut no_events())).await;
    let cut_off = (agent.history().iter())
        .filter_map(|m| match m {
            Message::Assistant(a) => a.tool_calls().map(|c| c.id.clone()).last(),
            _ => None,
        })
        .next_back()
        .unwrap();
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
        [
            (cut_off.clone(), json!({"own": 2})),
            (format!("{cut_off}.1"), json!({"inner": 1})),
            (format!("{cut_off}.2"), json!({"inner": 2})),
        ]
    );
}

/// Outside a durable run an inner call's context has none either.
#[test]
fn an_inner_call_outside_a_durable_run_records_nothing() {
    let ctx = ToolContext::new("/", crate::ShutWorkspace).with_tool_call_id("c");
    let inner = ToolContext::new("/", crate::ShutWorkspace)
        .with_durable_run_of(&ctx)
        .with_tool_call_id("c.1");
    assert!(inner.run_key().is_none());
    assert!(!inner.recorder().is_on());
}
