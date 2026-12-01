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
    run::{MemoryRunStore, RunKey, RunStore},
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{AdoptedPrograms, BackgroundCode, CodeTool, testkit::MemWorkspace};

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
    agent_behind(p, store, steps, None)
}

/// [`agent`], its Code running programs in `background` when there is one.
fn agent_behind(
    p: &ScriptedProvider,
    store: &MemoryRunStore,
    steps: &[ToolRef],
    background: Option<&BackgroundCode>,
) -> Agent {
    let tools = Tools::from_iter(steps.iter().cloned()).with(code_tool(steps, background));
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

/// A Code tool over `steps`, with `background` when there is one.
fn code_tool(steps: &[ToolRef], background: Option<&BackgroundCode>) -> CodeTool {
    let names: Vec<&str> = steps.iter().map(|t| t.name()).collect();
    let code = CodeTool::new(names, Tools::from_iter(steps.iter().cloned()));
    match background {
        Some(background) => code.with_background(background.clone()),
        None => code,
    }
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
struct Sub {
    log: Log,
    wait: usize,
    hang: Arc<Notify>,
    hung: AtomicBool,
}

impl Sub {
    fn new(log: &Log, wait: usize, hang: &Arc<Notify>) -> Self {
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
struct Flag(Mutex<Vec<&'static str>>);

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

fn count(log: &Log, line: &str) -> usize {
    log.lock().unwrap().iter().filter(|l| *l == line).count()
}

/// A program of subagents cut off runs again on resume, from the start:
/// the ones that finished answer from their records and are not asked
/// again, the one cut off goes on from where it was, and the program
/// returns as if nothing had stopped it.
#[tokio::test]
async fn a_resumed_program_of_subagents_asks_none_that_finished_again() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung))];
    let code = "const r = await Promise.all(['a', 'b', 'slow'].map((text) => tools.Sub({ text }))); return r.join('|')";
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, &steps);
    let killed = kill_when(&mut first, &key, &hung);
    tokio::time::timeout(std::time::Duration::from_secs(10), killed)
        .await
        .expect("the three ran together");
    drop(first);

    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, &steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let told = code_result(&p2);
    assert!(!code_answer(&p2).is_error, "{told}");
    assert!(told.contains("answer:a|answer:b|answer:slow"), "{told}");
    let log = &log;
    assert_eq!(
        (count(log, "work:a"), count(log, "work:b")),
        (1, 1),
        "{log:?}"
    );
    assert_eq!(count(log, "on:slow"), 1, "the one cut off goes on: {log:?}");
}

/// Run `code` over `steps` until `hung` says a call hangs, kill the run
/// there, and resume it in a new agent: the resumed model's Code result.
async fn killed_then_resumed(steps: &[ToolRef], code: &str, hung: &Notify) -> ToolResultMessage {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, steps);
    let killed = kill_when(&mut first, &key, hung);
    tokio::time::timeout(std::time::Duration::from_secs(10), killed)
        .await
        .expect("a call hung");
    drop(first);
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    code_answer(&p2)
}

/// haest's own lines of a Code result, after the fence.
fn own_lines(content: &str) -> String {
    super::own_lines(content).join("\n")
}

/// A call beside the others is matched by its tool and input, not by its
/// place: a resumed program that makes one with another input makes a new
/// call, and its result says which call on record it did not make again.
#[tokio::test]
async fn a_resumed_program_whose_call_differs_makes_a_new_one_and_says_what_it_left() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let code = "const f = await tools.Flag({}); await tools.Sub({ text: 'a' }); return await tools.Sub({ text: 'slow-' + f })";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ answer:slow-y"), "{told}");
    let own = own_lines(told);
    assert!(
        own.contains("did not make again 1 call(s)") && own.contains("Sub {text} (may have run)"),
        "{told}"
    );
    let log = &log;
    assert_eq!(count(log, "work:a"), 1, "answered from its record: {log:?}");
    assert_eq!(count(log, "work:slow-y"), 1, "a new call: {log:?}");
}

/// A replay that never reaches a call with side effects it had made
/// finishes, and says so after the fence: the call's tool, its inputs'
/// names, and how it fared. Nothing is said when it made them all again.
#[tokio::test]
async fn a_replay_that_never_makes_a_recorded_call_again_says_so() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let code = "const f = await tools.Flag({}); await tools.Sub({ text: 'a' }); if (f === 'x') { await tools.Sub({ text: 'slow' }); } return 'done ' + f";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ done y"), "{told}");
    let own = own_lines(told);
    assert!(
        own.contains("did not make again 1 call(s)") && own.contains("Sub {text} (may have run)"),
        "{told}"
    );
    let resumed = own.lines().find(|l| l.starts_with("[resumed:")).unwrap();
    assert!(!resumed.contains("Flag"), "a read is not named: {told}");

    // The same program going the same way: nothing to say.
    let log = Log::default();
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "x"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let answer = killed_then_resumed(&steps, code, &hung).await;
    assert!(answer.content.contains("→ done x"), "{}", answer.content);
    assert!(
        !answer.content.contains("did not make again"),
        "{}",
        answer.content
    );
}

/// One call of a fan-out refused before it started (a subagent over the
/// cap: it failed at once and recorded nothing of its own) does not stop
/// the replay: it runs as a new call, and the rest replay.
#[tokio::test]
async fn a_call_refused_before_it_started_runs_again_on_replay() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 1, &hung))];
    let code = "const r = await Promise.allSettled(['a', 'bad', 'slow'].map((text) => tools.Sub({ text }))); return r.map((x) => x.status).join('|')";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ fulfilled|rejected|fulfilled"), "{told}");
    assert!(!told.contains("did not make again"), "{told}");
    let log = &log;
    assert_eq!(count(log, "refused:bad"), 2, "asked again: {log:?}");
    assert_eq!(count(log, "work:a"), 1, "{log:?}");
    assert_eq!(count(log, "on:slow"), 1, "{log:?}");
}

/// A pipeline (each item: one subagent, then another over its answer)
/// replays whatever order its steps finish in: the second steps were made
/// in one order before the stop and come in the other on replay, and each
/// still finds its own record.
#[tokio::test]
async fn a_replayed_pipeline_matches_its_calls_whatever_order_they_come_in() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    // The first `slow` call hangs once three calls are done: `b`, the late
    // one, and the late one's second step.
    let steps = [ToolRef::new(Sub::new(&log, 3, &hung))];
    let code = "const r = await Promise.all(['late', 'b'].map(async (t) => { const x = await tools.Sub({ text: t }); return tools.Sub({ text: 'slow-' + x }) })); return r.join('|')";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(
        told.contains("→ answer:slow-answer:late|answer:slow-answer:b"),
        "{told}"
    );
    assert!(!told.contains("did not make again"), "{told}");
    let log = &log;
    for once in ["work:late", "work:b", "work:slow-answer:late"] {
        assert_eq!(count(log, once), 1, "{once}: {log:?}");
    }
    assert_eq!(count(log, "on:slow-answer:b"), 1, "it goes on: {log:?}");
}

/// Run `code` over `steps` until `hung` says a call hangs, suspend the run
/// there (a host stopping to go on later), and resume it in a new agent:
/// the resumed model's Code result.
async fn suspended_then_resumed(steps: &[ToolRef], code: &str, hung: &Notify) -> ToolResultMessage {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, steps);
    let control = first.control();
    let mut events = Vec::<LoopEvent>::new();
    let suspend = async {
        hung.notified().await;
        control.suspend();
    };
    let run = async { tokio::join!(first.run_durable(&key, "go", &mut events), suspend) };
    let (end, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .expect("the suspended run ends");
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    drop(first);
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    code_answer(&p2)
}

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

/// A call beside the others that keeps no record of its own and ends at
/// once (a message sent, a subagent stopped): on resume it can only be
/// reported, or with `again` it runs again. It logs `done:<name>`.
struct Aside {
    name: &'static str,
    again: bool,
    log: Log,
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

/// A program that made a call beside the others which its tool can only
/// report on resume (a message sent: it must not be sent again) is not run
/// again at all: it is answered from its records before anything goes on,
/// so no subagent it had running starts work the stop then cuts. With a
/// tool that runs such a call again (stopping a subagent twice is
/// harmless) the program is replayed.
#[tokio::test]
async fn a_program_with_a_call_that_cannot_be_made_again_is_answered_before_anything_goes_on() {
    let code = |aside: &str| {
        format!(
            "const slow = tools.Sub({{ text: 'slow' }}); await tools.Sub({{ text: 'a' }}); await tools.{aside}({{ text: 'hi' }}); return await slow"
        )
    };
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let aside = |name, again| {
        let log = log.clone();
        ToolRef::new(Aside { name, again, log })
    };
    // The slow call hangs once `a` and the call aside are done.
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung)), aside("Tell", false)];
    let answer = killed_then_resumed(&steps, &code("Tell"), &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("- Tell {text} (ok)"), "{told}");
    assert!(!told.contains("ran again from the start"), "{told}");
    assert_eq!(count(&log, "on:slow"), 0, "nothing goes on: {log:?}");
    assert_eq!(count(&log, "done:Tell"), 1, "not made again: {log:?}");

    let log = Log::default();
    let aside = |name, again| {
        let log = log.clone();
        ToolRef::new(Aside { name, again, log })
    };
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung)), aside("Halt", true)];
    let answer = killed_then_resumed(&steps, &code("Halt"), &hung).await;
    let told = &answer.content;
    assert!(!answer.is_error, "{told}");
    assert!(told.contains("→ answer:slow"), "{told}");
    assert_eq!(count(&log, "on:slow"), 1, "{log:?}");
    assert_eq!(count(&log, "done:Halt"), 2, "made again: {log:?}");
    assert_eq!(count(&log, "work:a"), 1, "{log:?}");
}

/// A call with side effects that does not run beside the others keeps the
/// old rule: made before the program has made again every call with side
/// effects on record, the program went another way, and stops there.
#[tokio::test]
async fn a_replayed_program_that_writes_before_its_recorded_calls_stops_there() {
    let log = Log::default();
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Step::new("Note", false, &log)),
        ToolRef::new(Sub::new(&log, 0, &hung)),
    ];
    let code = "const f = await tools.Flag({}); if (f === 'y') { await tools.Note({ text: 'n' }); } await tools.Sub({ text: 'slow' }); return 'done'";
    let answer = killed_then_resumed(&steps, code, &hung).await;
    let told = &answer.content;
    assert!(answer.is_error, "{told}");
    assert!(told.contains("ran again from the start"), "{told}");
    assert!(told.contains("it was stopped there"), "{told}");
    assert!(told.contains("Note"), "{told}");
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(at("may have run") < told.rfind("- Sub {text}").unwrap());
    let log = &log;
    assert_eq!(count(log, "Note"), 0, "the write did not run: {log:?}");
    assert_eq!(count(log, "on:slow"), 0, "{log:?}");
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

type Inbox = Arc<Mutex<Vec<String>>>;

/// Programs in the background, what each delivers kept in the inbox.
fn behind() -> (BackgroundCode, Inbox) {
    let inbox = Inbox::default();
    let heard = inbox.clone();
    let code = BackgroundCode::new(std::time::Duration::from_secs(60), move |text| {
        heard.lock().unwrap().push(text);
    });
    (code, inbox)
}

fn in_background(code: &str) -> haest_core::messages::AssistantMessage {
    let input = json!({"code": code, "run_in_background": true, "description": "fan out"});
    tool_answer(&[("c1", "Code", input)])
}

/// Every program has ended, within ten seconds.
async fn all_ended(code: &BackgroundCode) {
    tokio::time::timeout(std::time::Duration::from_secs(10), code.stopped())
        .await
        .expect("the programs end");
}

/// A program in the background in a durable run that a stop cut off is
/// taken on when the run's records are, in a new process: run again from
/// the start, its finished subagents answering from their records, the one
/// cut off going on, its result delivered under the same id. No new
/// program gets that id.
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_program_in_the_background_is_taken_on_after_a_stop() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 2, &hung))];
    let code = "const r = await Promise.all(['a', 'b', 'slow'].map((text) => tools.Sub({ text }))); return r.join('|')";
    let (first_bg, first_inbox) = behind();
    let p = ScriptedProvider::new([in_background(code), text_answer("started")]);
    let mut first = agent_behind(&p, &store, &steps, Some(&first_bg));
    first
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), hung.notified())
        .await
        .expect("the three ran");
    // The process stops while it runs: suspended, not done with.
    assert_eq!(first_bg.suspend_all(), 1);
    all_ended(&first_bg).await;
    drop(first);
    assert!(first_inbox.lock().unwrap().is_empty(), "not delivered");

    let records = store.load(&key).await.unwrap().unwrap().records;
    let (bg, inbox) = behind();
    let code_tool = code_tool(&steps, Some(&bg));
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let at = haest_core::run::RunStoreRef::new(store.clone());
    assert_eq!(code_tool.adopt(&records, &at, &ctx).running, ["c1"]);
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("[Code program c1 finished: fan out]"),
        "{said:?}"
    );
    assert!(
        said[0].contains("answer:a|answer:b|answer:slow"),
        "{said:?}"
    );
    let log = &log;
    assert_eq!(
        (count(log, "work:a"), count(log, "work:b")),
        (1, 1),
        "{log:?}"
    );
    assert_eq!(count(log, "on:slow"), 1, "{log:?}");

    let next = code_tool
        .execute(
            haest_core::tool::input(json!({"code": "return 1", "run_in_background": true}))
                .unwrap(),
            &ctx,
        )
        .await
        .unwrap();
    assert!(
        next.content.contains("Code program c2 "),
        "{}",
        next.content
    );
    all_ended(&bg).await;
}

/// A run store whose records land only at a flush, as a file's do: what
/// has landed is what a kill leaves.
#[derive(Clone, Default)]
struct Lagging {
    queued: Log,
    landed: Log,
}

impl Lagging {
    /// The program records that have landed, each as its `inner` word.
    fn landed(&self) -> Vec<String> {
        let landed = self.landed.lock().unwrap();
        (landed.iter())
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|r| r["state"]["inner"].as_str().map(String::from))
            .collect()
    }
}

struct LaggingSink(Lagging);

#[async_trait]
impl haest_core::session::SessionSink for LaggingSink {
    fn append(&self, record: &haest_core::session::SessionRecord) {
        let line = serde_json::to_string(record).unwrap();
        self.0.queued.lock().unwrap().push(line);
    }
    async fn flush(&self) -> std::io::Result<()> {
        let queued = std::mem::take(&mut *self.0.queued.lock().unwrap());
        self.0.landed.lock().unwrap().extend(queued);
        Ok(())
    }
}

#[async_trait]
impl RunStore for Lagging {
    fn sink(&self, _: &RunKey) -> haest_core::session::SessionSinkRef {
        LaggingSink(self.clone()).into()
    }
    async fn load(&self, _: &RunKey) -> std::io::Result<Option<haest_core::run::ReplayedRun>> {
        Ok(None)
    }
}

/// A program's end is on record before the model is told of it: its
/// result when it is delivered (write-ahead, with the text), and StopCode's
/// stop before StopCode answers. A kill right after loses neither.
#[tokio::test(flavor = "multi_thread")]
async fn a_programs_end_lands_before_the_model_hears_of_it() {
    let lag = Lagging::default();
    let at = haest_core::run::RunStoreRef::new(lag.clone());
    let recorder = |call: &str| haest_core::run::Recorder::for_call(&at, &RunKey::new("job"), call);
    let (bg, inbox) = behind();
    let (seat, _) = bg.start(recorder("k1")).unwrap();
    bg.deliver(seat, "[Code program c1 finished]\n\n42".into())
        .await;
    assert_eq!(inbox.lock().unwrap().len(), 1);
    assert_eq!(lag.landed(), ["background_done"]);
    let landed = lag.landed.lock().unwrap().join("\n");
    assert!(landed.contains("[Code program c1 finished]"), "{landed}");

    let (_seat, _) = bg.start(recorder("k2")).unwrap();
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let stop = crate::StopCodeTool::new(bg.clone());
    let input = haest_core::tool::input(json!({"id": "c2"})).unwrap();
    let out = stop.execute(input, &ctx).await.unwrap();
    assert_eq!(out.content, "Stopped Code program c2.");
    assert_eq!(lag.landed(), ["background_done", "background_end"]);
}

/// A program in the background that wrote and finished, its result
/// delivered and not taken in when haest stops: the resume hands the same
/// result on again, and runs nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_finished_programs_result_is_handed_on_again_not_run_again() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let steps = [ToolRef::new(Step::new("Note", false, &log))];
    let (bg, inbox) = behind();
    let code = "await tools.Note({ text: 'x' }); return 'the result 42'";
    let input = json!({"code": code, "run_in_background": true, "description": "writes"});
    let p = ScriptedProvider::new([
        tool_answer(&[("k1", "Code", input)]),
        text_answer("started"),
    ]);
    let mut first = agent_behind(&p, &store, &steps, Some(&bg));
    first
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("→ the result 42"), "{said:?}");
    // haest stops here, the result in the inbox and not taken in.
    bg.suspend_all();
    drop(first);

    let records = store.load(&key).await.unwrap().unwrap().records;
    let at = haest_core::run::RunStoreRef::new(store.clone());
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let (again, again_inbox) = behind();
    let tool = code_tool(&steps, Some(&again));
    let adopted = tool.adopt(&records, &at, &ctx);
    all_ended(&again).await;
    assert_eq!(*again_inbox.lock().unwrap(), said, "the same result");
    assert_eq!(count(&log, "Note"), 1, "nothing ran again: {log:?}");
    assert!(adopted.running.is_empty(), "{adopted:?}");
    assert_eq!(adopted.ended, ["c1"]);

    // Taken on twice, it is handed on once.
    let (twice, twice_inbox) = behind();
    let tool = code_tool(&steps, Some(&twice));
    tool.adopt(&records, &at, &ctx);
    assert_eq!(tool.adopt(&records, &at, &ctx), AdoptedPrograms::default());
    all_ended(&twice).await;
    assert_eq!(twice_inbox.lock().unwrap().len(), 1, "{twice_inbox:?}");
}

/// Taking the same programs on twice (a host's mistake) seats each once:
/// the program runs once and is delivered once.
#[tokio::test(flavor = "multi_thread")]
async fn taking_a_program_on_twice_seats_it_once() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 0, &hung))];
    let (bg, _) = behind();
    let input =
        json!({"code": "return await tools.Sub({ text: 'slow' })", "run_in_background": true});
    let p = ScriptedProvider::new([
        tool_answer(&[("k1", "Code", input)]),
        text_answer("started"),
    ]);
    let mut first = agent_behind(&p, &store, &steps, Some(&bg));
    first
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), hung.notified())
        .await
        .expect("it hangs");
    bg.suspend_all();
    all_ended(&bg).await;
    drop(first);

    let records = store.load(&key).await.unwrap().unwrap().records;
    let at = haest_core::run::RunStoreRef::new(store.clone());
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let (again, again_inbox) = behind();
    let tool = code_tool(&steps, Some(&again));
    tool.adopt(&records, &at, &ctx);
    tool.adopt(&records, &at, &ctx);
    assert_eq!(again.running(), ["c1"]);
    all_ended(&again).await;
    assert_eq!(again_inbox.lock().unwrap().len(), 1, "{again_inbox:?}");
    assert_eq!(count(&log, "on:slow"), 1, "{log:?}");
}

/// A program done with is not taken on again: one stopped (StopCode, or
/// a turn that ended), and one whose result main took in. One whose result
/// was delivered and not taken in is handed on again from its record.
#[tokio::test(flavor = "multi_thread")]
async fn a_durable_program_done_with_is_not_taken_on_again() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [ToolRef::new(Sub::new(&log, 0, &hung))];
    let quick = "return (await tools.Sub({ text: 'a' })) + '!'";
    let slow = "return await tools.Sub({ text: 'slow' })";
    let calls = |id: &str, code: &str| {
        let input = json!({"code": code, "run_in_background": true});
        tool_answer(&[(id, "Code", input)])
    };
    let (bg, inbox) = behind();
    let p = ScriptedProvider::new([
        calls("k1", quick),
        calls("k2", slow),
        text_answer("started"),
    ]);
    let mut first = agent_behind(&p, &store, &steps, Some(&bg));
    first
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(10), hung.notified())
        .await
        .expect("the slow one ran");
    // c2 is stopped for good; c1 delivered, and not taken in yet.
    assert!(bg.stop("c2"));
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    let records = store.load(&key).await.unwrap().unwrap().records;
    let at = haest_core::run::RunStoreRef::new(store.clone());
    let ctx = ToolContext::new("/p", MemWorkspace::from_files::<&str, &str>([]));
    let (again, again_inbox) = behind();
    let adopted = code_tool(&steps, Some(&again)).adopt(&records, &at, &ctx);
    assert_eq!(adopted.ended, ["c1"], "{adopted:?}");
    assert!(
        adopted.running.is_empty() && adopted.cut.is_empty(),
        "{adopted:?}"
    );
    all_ended(&again).await;
    let again_said = again_inbox.lock().unwrap().clone();
    assert_eq!(again_said, said, "the same result, handed on again");
    assert!(
        said[0].starts_with("[Code program c1 finished]") && said[0].contains("→ answer:a!"),
        "{said:?}"
    );
    assert_eq!(count(&log, "work:a"), 1, "nothing ran again: {log:?}");

    // Taken in now: done with.
    bg.taken_in(&format!("a message: {}", said[0]));
    let records = store.load(&key).await.unwrap().unwrap().records;
    let (third, _) = behind();
    let adopted = code_tool(&steps, Some(&third)).adopt(&records, &at, &ctx);
    assert_eq!(adopted, AdoptedPrograms::default());
}
