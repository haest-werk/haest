//! A call that waits ([`ToolOutput::waiting`]): the durable run ends
//! waiting with the call open, no later call runs, nothing ends the run;
//! resumed, the tool answers from its records (or waits again); outside a
//! durable run the call is answered with an error.

use serde_json::json;

use super::*;
use crate::{
    messages::{StopReason, ToolCall},
    run::{RecordError, Recorder, RunStoreRef, ToolRecord},
    testing::{text_answer, tool_answer},
    tool::ResumeCall,
};

/// Waits for a "go" record; answers with it once one is there.
struct Pause;

#[async_trait]
impl Tool for Pause {
    fn name(&self) -> &str {
        "Pause"
    }
    fn description(&self) -> String {
        "Wait for go.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test.pause"
    }
    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let went = records
            .iter()
            .find_map(|r| r.state.get("go").and_then(Value::as_str).map(String::from));
        Ok(ResumeCall::Answer(match went {
            Some(said) => ToolOutput::text(format!("went: {said}")),
            None => ToolOutput::waiting("still waiting for go"),
        }))
    }
    async fn execute(&self, _: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        ctx.record(&json!({"waiting": "go"}))
            .await
            .map_err(|e| ToolError::Failed(e.to_string()))?;
        Ok(ToolOutput::waiting("waiting for go"))
    }
}

fn pause_then_write() -> crate::messages::AssistantMessage {
    tool_answer(&[("c1", "Pause", json!({})), ("c2", "Write", json!({}))])
}

fn ended(store: &MemoryRunStore, key: &RunKey) -> bool {
    store.lines(key).iter().any(|l| l.contains("\"run_end\""))
}

#[tokio::test]
async fn a_call_that_waits_ends_the_run_waiting_and_a_resume_answers_it() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let tools = [ToolRef::new(Pause), Probe::new("Write", false, &log).arc()];
    let p = ScriptedProvider::new([pause_then_write()]);
    let (mut agent, _) = durable(&p, &store, &tools, None);
    let first = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!(first.stop_reason, StopReason::Waiting);
    assert!(!ended(&store, &key), "a wait does not end the run");
    assert!(runs(&log).is_empty(), "the call after the wait did not run");
    assert_eq!(p.requests().len(), 1);

    // Not gone yet: resumed, it waits again, and asks the model nothing.
    let p2 = ScriptedProvider::new([]);
    let (mut agent, _) = durable(&p2, &store, &tools, None);
    let again = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!(again.stop_reason, StopReason::Waiting);
    assert!(p2.requests().is_empty());
    assert!(runs(&log).is_empty());

    // The host records what woke it on the call's behalf; the run goes on.
    let woke = Recorder::for_call(&RunStoreRef::new(store.clone()), &key, "c1");
    woke.record(&json!({"go": "now"})).await.unwrap();
    let p3 = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p3, &store, &tools, None);
    let end = agent
        .run_durable(&key, "go", &mut no_events())
        .await
        .unwrap();
    assert_eq!(
        (end.stop_reason, end.text.as_str()),
        (StopReason::EndTurn, "done")
    );
    assert!(ended(&store, &key));
    assert_eq!(
        runs(&log),
        [run("Write", "c2", false)],
        "the later call ran once"
    );
    let sent: Vec<(String, String)> = results_sent(&p3, 0)
        .into_iter()
        .map(|r| (r.tool_call_id, r.content))
        .collect();
    assert_eq!(
        sent,
        [
            ("c1".to_string(), "went: now".to_string()),
            ("c2".to_string(), "Write:ok".to_string())
        ]
    );
}

#[tokio::test]
async fn outside_a_durable_run_a_call_that_waits_is_answered_with_an_error() {
    let (store, log) = (MemoryRunStore::new(), Log::default());
    let tools = [ToolRef::new(Pause), Probe::new("Write", false, &log).arc()];
    let p = ScriptedProvider::new([pause_then_write(), text_answer("ok")]);
    let (mut agent, _) = durable(&p, &store, &tools, None);
    let end = agent.run("go", &mut no_events()).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let sent = results_sent(&p, 1);
    assert_eq!(
        sent[0].content,
        "This turn cannot wait: it is not a durable run."
    );
    assert_eq!(runs(&log), [run("Write", "c2", false)]);
}
