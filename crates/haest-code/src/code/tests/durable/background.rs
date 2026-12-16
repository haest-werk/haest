//! A program in the background in a durable run: taken on at a resume,
//! its end on record before the model hears of it, and done with once
//! stopped or taken in.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest_core::{
    LoopEvent, ToolRef,
    run::{MemoryRunStore, RunKey, RunStore},
    testing::{ScriptedProvider, task_notifications, text_answer, tool_answer},
    tool::{Tool, ToolContext},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::{
    agent_behind, code_tool,
    stand_ins::{Log, Step, Sub, count},
};
use crate::{AdoptedPrograms, BackgroundCode, testkit::MemWorkspace};

pub(super) type Inbox = Arc<Mutex<Vec<String>>>;

/// Programs in the background, what each delivers kept in the inbox.
pub(super) fn behind() -> (BackgroundCode, Inbox) {
    let inbox = Inbox::default();
    let heard = inbox.clone();
    let code = BackgroundCode::new(std::time::Duration::from_secs(60), move |text| {
        heard.lock().unwrap().push(text);
    });
    (code, inbox)
}

pub(super) fn in_background(code: &str) -> haest_core::messages::AssistantMessage {
    let input = json!({"code": code, "run_in_background": true, "description": "fan out"});
    tool_answer(&[("c1", "Code", input)])
}

/// Every program has ended, within ten seconds.
pub(super) async fn all_ended(code: &BackgroundCode) {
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
    let [told] = task_notifications(&said[0]).try_into().unwrap();
    assert_eq!(
        (told.task_id.as_str(), told.status.as_deref()),
        ("c1", Some("completed"))
    );
    assert_eq!(told.summary, "Code program c1 finished: fan out");
    assert!(
        told.result
            .unwrap()
            .contains("answer:a|answer:b|answer:slow"),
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
    bg.deliver(seat, "c1's result: 42".into()).await;
    assert_eq!(inbox.lock().unwrap().len(), 1);
    assert_eq!(lag.landed(), ["background_done"]);
    let landed = lag.landed.lock().unwrap().join("\n");
    assert!(landed.contains("c1's result: 42"), "{landed}");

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
    let [told] = task_notifications(&said[0]).try_into().unwrap();
    assert_eq!(
        (told.task_id.as_str(), told.status.as_deref()),
        ("c1", Some("completed"))
    );
    assert!(told.result.unwrap().contains("→ answer:a!"), "{said:?}");
    assert_eq!(count(&log, "work:a"), 1, "nothing ran again: {log:?}");

    // Taken in now: done with.
    bg.taken_in(&format!("a message: {}", said[0]));
    let records = store.load(&key).await.unwrap().unwrap().records;
    let (third, _) = behind();
    let adopted = code_tool(&steps, Some(&third)).adopt(&records, &at, &ctx);
    assert_eq!(adopted, AdoptedPrograms::default());
}
