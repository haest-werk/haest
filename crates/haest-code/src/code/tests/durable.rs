//! A Code call in a durable run the process died in: a program that may
//! write is not run again, and its call is answered with what its inner
//! calls recorded; one that may only read runs again.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use haest_core::{
    Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, StopReason, ToolRef, Tools,
    messages::{Message, ToolResultMessage},
    run::{MemoryRunStore, RunKey},
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{CodeTool, testkit::MemWorkspace};

type Log = Arc<Mutex<Vec<String>>>;

/// A tool that logs each run; one that `hangs` never returns from its
/// first run (the process dies there).
struct Step {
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
    fn new(name: &'static str, read_only: bool, log: &Log) -> Self {
        Self {
            name,
            read_only,
            together: None,
            log: log.clone(),
            hang: None,
            hung: AtomicBool::new(false),
        }
    }

    fn hangs(mut self, signal: &Arc<Notify>) -> Self {
        self.hang = Some(signal.clone());
        self
    }

    /// Its calls run together, and each hangs: `signal` once `n` have run.
    fn together(mut self, n: usize, signal: &Arc<Notify>) -> Self {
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

/// An agent whose tools are Code over `steps` and the steps themselves,
/// keeping its runs in `store`.
fn agent(p: &ScriptedProvider, store: &MemoryRunStore, steps: &[ToolRef]) -> Agent {
    let names: Vec<&str> = steps.iter().map(|t| t.name()).collect();
    let callable = Tools::from_iter(steps.iter().cloned());
    let code = CodeTool::new(names, callable.clone());
    let tools = callable.with(code);
    let shared = SharedDeps::new(
        p.resolver(),
        "/p",
        MemWorkspace::from_files::<&str, &str>([]),
    )
    .with_run_store(store.clone());
    Agent::new(
        AgentDeps::new(shared, tools, ""),
        AgentOptions::new("scripted:m"),
    )
}

fn program(code: &str) -> haest_core::messages::AssistantMessage {
    tool_answer(&[("c1", "Code", json!({"code": code}))])
}

/// Drive `agent` on `key` until `signal` says a tool hung, then drop the run.
async fn kill_when(agent: &mut Agent, key: &RunKey, signal: &Notify) {
    let mut events = Vec::<LoopEvent>::new();
    tokio::select! {
        end = agent.run_durable(key, "go", &mut events) => {
            panic!("the run ended: {end:?}")
        }
        () = signal.notified() => {}
    }
}

/// What `p`'s first request sent as the Code call's result.
fn code_result(p: &ScriptedProvider) -> String {
    code_answer(p).content
}

/// The Code call's answer as the resumed model read it.
fn code_answer(p: &ScriptedProvider) -> ToolResultMessage {
    (p.requests()[0].messages.iter())
        .find_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == "c1" => Some(r.clone()),
            _ => None,
        })
        .expect("the Code call's result")
}

#[tokio::test]
async fn a_cut_off_program_that_may_write_is_answered_from_its_records() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Step::new("Send", false, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Note({ text: 'first' }); await tools.Send({}); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);
    assert_eq!(*log.lock().unwrap(), ["Look", "Note", "Send"]);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(
        *log.lock().unwrap(),
        ["Look", "Note", "Send"],
        "the program is not run again"
    );
    // Each call once, in order, under how it fared: Look and Note finished,
    // Send may have run.
    let told = code_result(&p2);
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(
        code_answer(&p2).is_error,
        "the program did not finish: {told}"
    );
    let (finished, started) = (at("finished"), at("may have run"));
    assert!(finished < at("- Look {} (ok)") && at("- Look") < at("- Note {text} (ok)"));
    assert!(at("- Note") < started && started < at("- Send {}"));
    assert!(!told.contains("Send {} ("), "Send has no flag: {told}");
}

#[tokio::test]
async fn a_cut_off_program_over_read_only_tools_runs_again_on_resume() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Look", true, &log)),
        ToolRef::new(Step::new("Scan", true, &log).hangs(&hung)),
    ];
    let code = "await tools.Look({}); await tools.Scan({}); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(*log.lock().unwrap(), ["Look", "Scan", "Look", "Scan"]);
    assert!(code_result(&p2).contains("→ done"), "{}", code_result(&p2));
    // Nothing was recorded for it: it only reads.
    assert!(
        !store.lines(&key).iter().any(|l| l.contains("tool_state")),
        "{:?}",
        store.lines(&key)
    );
}

/// Calls that run side by side (subagents) are still calls with side
/// effects: each is on record before it starts, so the resumed model is
/// told the one cut off may have run.
#[tokio::test]
async fn calls_that_run_together_are_on_record_before_they_start() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(
        Step::new("Fan", false, &log).together(2, &hung),
    )];
    let code =
        "await Promise.all([tools.Fan({ text: 'a' }), tools.Fan({ text: 'b' })]); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    // Both run while neither has ended: one waiting for the other never gets here.
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        kill_when(&mut first, &key, &hung),
    )
    .await
    .expect("the two calls ran together");
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    let told = code_result(&p2);
    assert!(told.contains("may have run"), "{told}");
    assert!(told.contains("- Fan {text}"), "{told}");
    assert_eq!(log.lock().unwrap().len(), 2, "not run again");
}

/// What a program hands its inner calls may be a secret it worked out (a
/// token read from a file): their records keep the tool and its inputs'
/// names, never a value, and the answer on resume lists them so.
#[tokio::test]
async fn a_cut_off_programs_records_keep_no_input_value() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Step::new("Send", false, &log).hangs(&hung)),
    ];
    // The value is worked out at run time: the program's text never holds it.
    let code = "const t = ['sk', 'live', 'Zq9'].join('-'); await tools.Note({ text: t }); await tools.Send({ text: t }); return 'done'";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    kill_when(&mut first, &key, &hung).await;
    drop(first);
    let secret = "sk-live-Zq9";
    let lines = store.lines(&key);
    assert!(lines.iter().any(|l| l.contains("tool_state")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains(secret)), "{lines:#?}");

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    let told = code_result(&p2);
    assert!(!told.contains(secret), "{told}");
    assert!(
        told.contains("Note {text}") && told.contains("Send {text}"),
        "{told}"
    );
}
