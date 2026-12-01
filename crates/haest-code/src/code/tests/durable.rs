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

use crate::{BackgroundCode, CodeTool, testkit::MemWorkspace};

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
        let record = ctx.recorder();
        assert!(record.is_on(), "a subagent's call is in the durable run");
        if ctx.resumed_records().is_empty() {
            record.record(&SubRecord::Started).await.unwrap();
        } else {
            self.logged(format!("on:{text}"));
        }
        self.logged(format!("work:{text}"));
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

/// A resumed program that makes another call where it had made one with
/// side effects stops there: it went another way, and its call is answered
/// with what its calls did, before the stop and since.
#[tokio::test]
async fn a_resumed_program_that_goes_another_way_stops_there() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let hung = Arc::new(Notify::new());
    let steps = [
        ToolRef::new(Flag(Mutex::new(vec!["x", "y"]))),
        ToolRef::new(Sub::new(&log, 1, &hung)),
    ];
    let code = "const f = await tools.Flag({}); await tools.Sub({ text: 'a' }); await tools.Sub({ text: 'slow-' + f }); return 'done'";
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
    let told = code_result(&p2);
    assert!(code_answer(&p2).is_error, "{told}");
    assert!(told.contains("ran again from the start"), "{told}");
    assert!(
        told.contains("its call 3 (Sub) is not the call it made there before"),
        "{told}"
    );
    let at = |needle: &str| (told.find(needle)).unwrap_or_else(|| panic!("{needle}: {told}"));
    assert!(at("- Flag {} (ok)") < at("- Sub {text} (ok)"));
    assert!(at("may have run") < told.rfind("- Sub {text}").unwrap());
    let log = &log;
    assert_eq!(count(log, "work:a"), 1, "{log:?}");
    assert_eq!(count(log, "work:slow-y"), 0, "not run: {log:?}");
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
    assert_eq!(code_tool.adopt(&records, &at, &ctx), ["c1"]);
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

/// A program done with is not taken on again: one stopped (StopCode, or
/// a turn that ended), and one whose result main took in. One whose result
/// was delivered and not taken in is: a resume delivers it again.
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
    assert_eq!(
        code_tool(&steps, Some(&again)).adopt(&records, &at, &ctx),
        ["c1"]
    );
    all_ended(&again).await;
    let again_said = again_inbox.lock().unwrap().clone();
    assert_eq!(again_said.len(), 1, "delivered again: {again_said:?}");
    let delivered =
        |s: &str| s.starts_with("[Code program c1 finished]") && s.contains("→ answer:a!");
    assert!(
        delivered(&said[0]) && delivered(&again_said[0]),
        "{again_said:?}"
    );
    assert_eq!(
        count(&log, "work:a"),
        1,
        "answered from its record: {log:?}"
    );

    // Taken in now: done with.
    bg.taken_in(&format!("a message: {}", said[0]));
    let records = store.load(&key).await.unwrap().unwrap().records;
    let (third, _) = behind();
    assert!(
        code_tool(&steps, Some(&third))
            .adopt(&records, &at, &ctx)
            .is_empty()
    );
}
