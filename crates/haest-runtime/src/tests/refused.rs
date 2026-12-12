//! `/disable-tool` and `/enable-tool` (D92): a refused tool stays offered,
//! every call to it is answered as refused before any mod (the approval
//! gate included) is asked, `/enable-tool` brings it back, the set is saved
//! with the session and a subagent is held to it.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use async_trait::async_trait;
use haest_core::{
    LoopEvent, Message, ToolContext, ToolOutput, ToolRef, Tools,
    error::BoxError,
    fs::MemFs,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::{JsonMap, Tool, ToolError},
};
use haest_mods::{Before, Mod, ModEnv, ModToolCall};
use haest_settings::Settings;
use serde_json::{Value, json};

use super::hardcoded;
use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, UnknownTool, World, build, testkit::Recorded,
};

mod code;
mod deferred;

/// How often the probe ran, and how often a mod was asked about a call.
#[derive(Clone, Default)]
struct Counts {
    ran: Arc<AtomicUsize>,
    asked: Arc<AtomicUsize>,
}

impl Counts {
    fn ran(&self) -> usize {
        self.ran.load(Ordering::SeqCst)
    }
    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

struct Probe(Counts);

#[async_trait]
impl Tool for Probe {
    fn name(&self) -> &str {
        "Probe"
    }
    fn description(&self) -> String {
        "Probe the world".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "probe"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.0.ran.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::text("probed"))
    }
}

/// A host mod that adds the probe and counts every `tool.before` it sees.
struct Watch(Counts);

#[async_trait]
impl Mod for Watch {
    fn name(&self) -> &str {
        "watch"
    }
    fn tools(&self) -> Tools {
        Tools::from_iter([ToolRef::new(Probe(self.0.clone()))])
    }
    async fn tool_before(
        &self,
        _: &ModToolCall,
        _: &ToolContext,
        _: &ModEnv,
    ) -> Result<Before, BoxError> {
        self.0.asked.fetch_add(1, Ordering::SeqCst);
        Ok(Before::Pass)
    }
}

async fn conversation(
    fs: &Arc<MemFs>,
    settings: Settings,
    model: &ScriptedProvider,
    counts: &Counts,
    resume: Resume,
) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver())
        .with_mod(Watch(counts.clone()));
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Recorded::default(), crate::testkit::Deny, opts)
        .await
        .unwrap()
}

/// The results of every call of `name` in `rt`'s history: is_error each.
fn results(rt: &Runtime<Recorded>, name: &str) -> Vec<bool> {
    (rt.agent().history().iter())
        .filter_map(|m| match m {
            Message::Tool(t) if t.tool_name == name => Some(t.is_error),
            _ => None,
        })
        .collect()
}

fn probe_call() -> haest_core::AssistantMessage {
    tool_answer(&[("p1", "Probe", json!({}))])
}

async fn turn(rt: &mut Runtime<Recorded>) {
    let outcome = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
}

#[tokio::test]
async fn a_disabled_tool_stays_offered_and_is_refused_before_any_mod_until_enabled() {
    let model = ScriptedProvider::new([
        probe_call(),
        text_answer("refused"),
        probe_call(),
        text_answer("ran"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;

    rt.slash("/disable-tool Probe", &Default::default()).await;
    assert_eq!(rt.refused_tools(), ["Probe"]);
    turn(&mut rt).await;
    assert_eq!(counts.ran(), 0, "a refused call never runs");
    assert_eq!(
        counts.asked(),
        0,
        "no mod, the approval gate included, is asked"
    );
    assert_eq!(results(&rt, "Probe"), [true]);
    let offered = |i: usize| model.requests()[i].tools.iter().any(|t| t.name == "Probe");
    assert!(offered(1), "the refused tool stays in the list");

    rt.slash("/enable-tool Probe", &Default::default()).await;
    assert!(rt.refused_tools().is_empty());
    turn(&mut rt).await;
    assert_eq!((counts.ran(), counts.asked()), (1, 1));
    assert_eq!(results(&rt, "Probe"), [true, false]);
    // The cache holds: refused or not, every request offers the same list.
    let requests = model.requests();
    assert_eq!(requests.len(), 4);
    for r in &requests[1..] {
        assert_eq!(r.tools, requests[0].tools);
    }
}

#[tokio::test]
async fn the_refused_tools_are_saved_with_the_session_and_come_back_on_resume() {
    let model = ScriptedProvider::new([]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;
    assert!(
        rt.refused_tools().is_empty(),
        "a new session refuses nothing"
    );
    assert_eq!(rt.set_tool_refused("Probe", true), Ok(true));
    assert_eq!(rt.set_tool_refused("Read", true), Ok(true));
    assert_eq!(rt.set_tool_refused("Read", true), Ok(false), "no change");
    assert_eq!(rt.set_tool_refused("Read", false), Ok(true));
    drop(rt);

    // A /clear keeps them, in the new session's file too.
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::Latest).await;
    rt.clear().await.unwrap();
    assert_eq!(rt.refused_tools(), ["Probe"]);
    drop(rt);

    let rt = conversation(&fs, hardcoded(), &model, &counts, Resume::Latest).await;
    assert_eq!(rt.refused_tools(), ["Probe"]);
}

#[tokio::test]
async fn a_subagent_is_held_to_the_refused_tools() {
    let model = ScriptedProvider::new([
        tool_answer(&[(
            "a1",
            "Agent",
            json!({"description": "probe", "prompt": "probe it"}),
        )]),
        probe_call(),
        text_answer("sub done"),
        text_answer("main done"),
    ]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let settings = Settings {
        agents: true,
        ..hardcoded()
    };
    let mut rt = conversation(&fs, settings, &model, &counts, Resume::New).await;
    rt.set_tool_refused("Probe", true).unwrap();
    turn(&mut rt).await;
    assert_eq!(model.requests().len(), 4, "the subagent ran");
    assert_eq!((counts.ran(), counts.asked()), (0, 0));
}

#[tokio::test]
async fn an_unknown_name_is_an_error_that_lists_the_real_tools() {
    let model = ScriptedProvider::new([]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let mut rt = conversation(&fs, hardcoded(), &model, &counts, Resume::New).await;
    let err = rt.set_tool_refused("Nope", true).unwrap_err();
    assert_eq!(err.name, "Nope");
    assert!(err.known.iter().any(|n| n == "Probe"), "{:?}", err.known);
    assert!(err.known.iter().any(|n| n == "Read"), "{:?}", err.known);
    assert!(rt.set_tool_refused("Nope", false).is_err());

    // A name in another case: the message points at the tool, past its list.
    let known: Vec<String> = (0..100).map(|i| format!("mcp__s__t{i}")).collect();
    let bash = UnknownTool {
        name: "bash".into(),
        known: known.into_iter().chain(["Bash".to_string()]).collect(),
    };
    let text = bash.to_string();
    assert!(text.contains("\"Bash\""), "{text}");
    assert!(!text.contains("mcp__s__t99"), "the list is cut: {text}");

    // `ask` is ANVIL, no tool: nothing is refused, and the human is told.
    let said = rt.ui().warnings().len();
    rt.slash("/disable-tool ask", &Default::default()).await;
    assert!(rt.refused_tools().is_empty());
    assert_eq!(rt.ui().warnings().len(), said + 1);
}
