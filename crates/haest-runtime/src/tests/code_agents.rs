//! Subagents from a Code program: with `code_tools` naming Agent, main's
//! program (and a subagent's) calls it, its calls run side by side, and the
//! hub's cap on running subagents refuses one over it at once.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, LoopEvent, Message, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    ResolvedModel, StopReason,
    caps::SubagentCaps,
    fs::MemFs,
    provider::ModelError,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// Main answers from its script; each subagent waits until `need` of them
/// are asking at once (5 s at most), then answers "together", else
/// "alone". What each subagent's Code tool says is kept.
#[derive(Clone)]
pub(super) struct Fan {
    main: Arc<Mutex<VecDeque<AssistantMessage>>>,
    need: usize,
    arrived: Arc<AtomicUsize>,
    pub(super) sub_code: Arc<Mutex<Vec<String>>>,
}

impl Fan {
    pub(super) fn new(main: impl IntoIterator<Item = AssistantMessage>, need: usize) -> Self {
        Self {
            main: Arc::new(Mutex::new(main.into_iter().collect())),
            need,
            arrived: Arc::default(),
            sub_code: Arc::default(),
        }
    }

    fn resolver(
        &self,
    ) -> impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static {
        let model = self.clone();
        move |_: &str| Ok(ResolvedModel::new(model.clone(), "m"))
    }
}

impl Provider for Fan {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if !req.system.contains("# You are a subagent") {
            let next = self.main.lock().unwrap().pop_front();
            let next = next.unwrap_or_else(|| text_answer("done"));
            return Box::pin(stream::once(async move { ProviderEvent::Done(next) }));
        }
        if let Some(code) = req.tools.iter().find(|t| t.name == "Code") {
            self.sub_code.lock().unwrap().push(code.description.clone());
        }
        self.arrived.fetch_add(1, Ordering::SeqCst);
        let (arrived, need) = (self.arrived.clone(), self.need);
        // A brief with a schema gets its answer as JSON.
        let typed = (req.messages.iter()).any(|m| match m {
            Message::User(u) => u.content.contains("matches this JSON Schema"),
            _ => false,
        });
        let cancel = req.cancel.clone();
        Box::pin(stream::once(async move {
            let all_in = async {
                while arrived.load(Ordering::SeqCst) < need {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            // Stopped (StopAgent), it ends its stream as a provider does.
            let together = tokio::select! {
                waited = tokio::time::timeout(Duration::from_secs(5), all_in) => waited,
                () = cancel.cancelled() => {
                    let mut stopped = AssistantMessage::start("scripted", "m");
                    stopped.stop_reason = StopReason::Aborted;
                    return ProviderEvent::Done(stopped);
                }
            };
            let said = if together.is_ok() {
                "together"
            } else {
                "alone"
            };
            let answer = if typed {
                json!({ "said": said }).to_string()
            } else {
                said.to_string()
            };
            ProviderEvent::Done(text_answer(&answer))
        }))
    }
}

/// Code with Agent among its tools, subagents capped by `caps`, nothing else.
pub(super) fn settings(caps: SubagentCaps) -> Settings {
    Settings {
        code: true,
        code_tools: vec!["Agent".into()],
        agents: true,
        subagents: caps,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

pub(super) async fn built(settings: Settings, model: &Fan) -> Runtime<Recorded> {
    let fs = Arc::new(MemFs::new());
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

/// Main's call of Code with `program`.
pub(super) fn code(program: &str) -> AssistantMessage {
    tool_answer(&[("c1", "Code", json!({ "code": program }))])
}

/// The Code call's result, as main's model read it.
pub(super) fn code_result(rt: &Runtime<Recorded>) -> String {
    (rt.agent().history().iter())
        .find_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == "c1" => Some(r.content.clone()),
            _ => None,
        })
        .expect("the Code call's result")
}

/// `n` subagents at once, each settled to what it answered or why it was refused.
pub(super) fn fan_out(n: usize) -> String {
    format!(
        "const rs = await Promise.allSettled([...Array({n}).keys()].map(i =>
           tools.Agent({{ description: 'look ' + i, prompt: 'find ' + i }})))
         return rs.map(r => r.status === 'fulfilled'
           ? (r.value.includes('together') ? 'together' : r.value)
           : 'refused: ' + r.reason.message).join(' | ')"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_runs_its_subagents_side_by_side() {
    let model = Fan::new([code(&fan_out(3))], 3);
    let mut rt = built(settings(SubagentCaps::default()), &model).await;
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert!(end.error.is_none(), "{:?}", end.error);
    let told = code_result(&rt);
    assert!(told.contains("→ together | together | together"), "{told}");
    rt.shut_down().await;
}

/// The hub's cap on subagents running at once holds for a program's calls
/// too: one over it is refused at once, never held back until one ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_over_the_subagent_cap_is_refused_at_once() {
    let caps = SubagentCaps {
        max_concurrent: 2,
        ..SubagentCaps::default()
    };
    let model = Fan::new([code(&fan_out(3))], 2);
    let mut rt = built(settings(caps), &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let told = code_result(&rt);
    assert_eq!(told.matches("together").count(), 2, "{told}");
    assert!(told.contains("refused: "), "{told}");
    assert!(told.contains("at most 2 at once"), "{told}");
    rt.shut_down().await;
}

/// Code's list gives the cap's number on Agent's line, and teaches a
/// fan-out that survives it: settled batches, never one `Promise.all`.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_is_told_how_many_subagents_run_at_once() {
    let caps = SubagentCaps {
        max_concurrent: 3,
        ..SubagentCaps::default()
    };
    let model = Fan::new([], 1);
    let rt = built(settings(caps), &model).await;
    let code_tool = (rt.agent().deps().tools().tools().iter())
        .find(|t| t.name() == "Code")
        .map(|t| t.description())
        .unwrap();
    let line = (code_tool.lines())
        .find(|l| l.starts_with("Agent("))
        .unwrap_or_default();
    assert!(line.contains("at most 3 at once"), "{line}");
    assert!(!line.ends_with('…'), "the summary is whole: {line}");
    assert!(
        code_tool.contains("Promise.allSettled(batch"),
        "{code_tool}"
    );
    assert!(!code_tool.contains("Promise.all("), "{code_tool}");
    rt.shut_down().await;
}

/// With a schema, each call of the fan-out resolves to its subagent's
/// answer as an object, and Code's list says Agent takes one.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_gets_its_subagents_answers_as_values() {
    let program = "const schema = { type: 'object', properties: { said: { type: 'string' } }, required: ['said'] }
         const rs = await Promise.all([0, 1, 2].map(i =>
           tools.Agent({ description: 'look ' + i, prompt: 'find ' + i, schema })))
         return rs.map(r => typeof r === 'object' ? r.said : 'text: ' + r).join(' | ')";
    let model = Fan::new([code(program)], 3);
    let mut rt = built(settings(SubagentCaps::default()), &model).await;
    let code_tool = (rt.agent().deps().tools().tools().iter())
        .find(|t| t.name() == "Code")
        .map(|t| t.description())
        .unwrap();
    let line = (code_tool.lines())
        .find(|l| l.starts_with("Agent("))
        .unwrap_or_default();
    assert!(line.contains("schema?: "), "{line}");
    assert!(
        line.contains("): string | unknown  // Run a subagent"),
        "{line}"
    );
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let told = code_result(&rt);
    assert!(told.contains("→ together | together | together"), "{told}");
    rt.shut_down().await;
}

/// A program steers and stops a subagent it started while that one still
/// runs: SendMessage and TaskStop go beside its Agent call, not after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_steers_and_stops_a_subagent_it_started() {
    let program = "const a = tools.Agent({ name: 'a', description: 'wait', prompt: 'wait' })
         await tools.SendMessage({ to: 'a', message: 'hurry' })
         await tools.TaskStop({ task_id: 'a' })
         const answer = await a
         return answer.includes('alone') ? 'it ran to its end' : 'stopped while it ran'";
    // Its one subagent waits for a second that never comes (5 s at most).
    let model = Fan::new([code(program)], 2);
    let settings = Settings {
        code_tools: ["Agent", "SendMessage", "TaskStop"].map(Into::into).into(),
        ..settings(SubagentCaps::default())
    };
    let mut rt = built(settings, &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let told = code_result(&rt);
    assert!(told.contains("→ stopped while it ran"), "{told}");
    rt.shut_down().await;
}

/// At the depth cap a subagent has no Agent, only SendMessage and
/// TaskStop: its Code says they run side by side and teaches no fan-out
/// of either.
#[tokio::test(flavor = "multi_thread")]
async fn at_the_depth_cap_code_teaches_no_fan_out_of_messages() {
    let caps = SubagentCaps {
        max_depth: 1,
        ..SubagentCaps::default()
    };
    let model = Fan::new([code(&fan_out(1))], 1);
    let settings = Settings {
        code_tools: vec!["*".into()],
        ..settings(caps)
    };
    let mut rt = built(settings, &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let offered = model.sub_code.lock().unwrap().clone();
    assert_eq!(offered.len(), 1, "one subagent, Code offered");
    let code_tool = &offered[0];
    assert!(
        !code_tool.lines().any(|l| l.starts_with("Agent(")),
        "{code_tool}"
    );
    assert!(code_tool.contains("SendMessage"), "{code_tool}");
    assert!(code_tool.contains("run side by side"), "{code_tool}");
    for taught in ["tools.SendMessage(", "tools.TaskStop("] {
        assert!(!code_tool.contains(taught), "{taught}: {code_tool}");
    }
    rt.shut_down().await;
}

/// A subagent's Code tool reaches its own Agent tool, as main's does.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_code_tool_may_call_its_own_agent_tool() {
    let model = Fan::new([code(&fan_out(1))], 1);
    let mut rt = built(settings(SubagentCaps::default()), &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let offered = model.sub_code.lock().unwrap().clone();
    assert_eq!(offered.len(), 1, "one subagent, Code offered");
    assert!(offered[0].contains("Agent("), "{}", offered[0]);
    rt.shut_down().await;
}
