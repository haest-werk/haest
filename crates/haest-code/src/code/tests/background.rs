//! A program in the background: the call returns its id at once, the
//! program runs on its own (past the turn's stop), and what it printed is
//! handed to the host when it ends; StopCode stops one, unheard. With no
//! [`BackgroundCode`] the tool reads and runs as it always did.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use haest_core::{
    Tools,
    caps::ConversationCaps,
    ledger::{Ledger, NoLedgerHooks},
    testing::{Notified, task_notifications},
    tool::{Tool, ToolOutput},
};
use serde_json::json;

use super::{arc, printed, probe, run_in, stop::Member};
use crate::{
    BackgroundCode, CodeTool, MAX_BACKGROUND_PROGRAMS, StopCodeTool,
    testkit::{MemWorkspace, Probe, ctx, input},
};

type Inbox = Arc<Mutex<Vec<String>>>;

/// Programs of `timeout` each, what they print kept in the inbox.
fn background(timeout: Duration) -> (BackgroundCode, Inbox) {
    let inbox = Inbox::default();
    let heard = inbox.clone();
    let code = BackgroundCode::new(timeout, move |text| heard.lock().unwrap().push(text));
    (code, inbox)
}

/// A Code tool that may call `tools`, with `background`.
fn code_with(tools: Tools, background: &BackgroundCode) -> CodeTool {
    let names: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
    CodeTool::new(names, tools).with_background(background.clone())
}

async fn in_background(code: &CodeTool, program: &str) -> ToolOutput {
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let extra = json!({"run_in_background": true, "description": "count"});
    run_in(code, program, extra, &c).await
}

/// A delivered message: the one `<task-notification>` block it is (T172),
/// for program `id`.
fn notice(said: &str, id: &str) -> Notified {
    let [n] = task_notifications(said)
        .try_into()
        .unwrap_or_else(|_| panic!("one block: {said}"));
    assert_eq!(n.task_id, id, "{said}");
    n
}

/// The Code result in a delivered message: its `<result>`.
fn result(said: &str) -> String {
    notice(said, "c1").result.unwrap_or_default()
}

/// Every program has ended, within five seconds.
async fn all_ended(code: &BackgroundCode) {
    tokio::time::timeout(Duration::from_secs(5), code.stopped())
        .await
        .expect("the programs end");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_the_background_returns_its_id_at_once_and_its_printout_later() {
    let slow = probe("Slow", true, 400);
    let (bg, inbox) = background(Duration::from_secs(60));
    let code = code_with(Tools::from_iter([arc(&slow)]), &bg);
    let began = Instant::now();
    let out = in_background(
        &code,
        "await tools.Slow({}); console.log('looked'); return 7",
    )
    .await;
    assert!(began.elapsed() < Duration::from_millis(300), "at once");
    assert!(!out.is_error, "{}", out.content);
    assert!(out.content.contains("c1"), "{}", out.content);
    assert!(inbox.lock().unwrap().is_empty(), "nothing yet");
    assert_eq!(bg.running(), ["c1"]);

    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    assert_eq!(said.len(), 1, "{said:?}");
    let told = notice(&said[0], "c1");
    assert_eq!(told.status.as_deref(), Some("completed"));
    assert_eq!(told.summary, "Code program c1 finished: count");
    // The printout a foreground run gives, fence and all.
    assert_eq!(printed(&result(&said[0])), "looked\n→ 7");
    assert!(
        result(&said[0]).contains("[1 tool call(s): Slow x1]"),
        "{}",
        said[0]
    );
    assert_eq!(slow.calls(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_in_the_background_runs_past_the_turns_stop() {
    let slow = probe("Slow", true, 300);
    let (bg, inbox) = background(Duration::from_secs(60));
    let code = code_with(Tools::from_iter([arc(&slow)]), &bg);
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let mut call = input(json!({"run_in_background": true}));
    call.insert("code".into(), json!("await tools.Slow({}); return 'on'"));
    code.execute(call, &c).await.unwrap();
    c.cancel().cancel();
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().clone();
    let told = notice(&said[0], "c1");
    assert_eq!(told.status.as_deref(), Some("completed"));
    assert_eq!(told.summary, "Code program c1 finished");
    assert_eq!(printed(&result(&said[0])), "→ on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_throws_or_hits_its_deadline_is_delivered_as_it_ended() {
    let (bg, inbox) = background(Duration::from_millis(1500));
    let code = code_with(Tools::new(), &bg);
    in_background(&code, "throw new Error('no luck')").await;
    // Its own deadline, not the foreground's ten minutes: the most it may ask for too.
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let extra = json!({"run_in_background": true, "timeout": 600_000});
    run_in(&code, "while (true) {}", extra, &c).await;
    all_ended(&bg).await;
    // One that asked for less than the most it may have.
    let extra = json!({"run_in_background": true, "timeout": 1000});
    run_in(&code, "while (true) {}", extra, &c).await;
    all_ended(&bg).await;
    let heard = inbox.lock().unwrap().clone();
    let said = heard.join("\n---\n");
    assert!(said.contains("✗ Uncaught Error: no luck"), "{said}");
    assert!(
        said.contains("[stopped: the run hit its 1.5s deadline"),
        "{said}"
    );
    // Neither is headed as finished: one failed, the others did not finish.
    assert!(!said.contains("finished"), "{said}");
    let of = |id: &str| {
        let s = heard
            .iter()
            .find(|s| s.contains(&format!("<task-id>{id}<")));
        notice(s.unwrap_or_else(|| panic!("{id}: {said}")), id)
    };
    let (c1, c2, c3) = (of("c1"), of("c2"), of("c3"));
    assert_eq!(
        (c1.status.as_deref(), c1.summary.as_str()),
        (Some("failed"), "Code program c1 failed: count")
    );
    for (n, id) in [(&c2, "c2"), (&c3, "c3")] {
        let summary = format!("Code program {id} did not finish");
        assert_eq!(
            (n.status.as_deref(), n.summary.as_str()),
            (Some("killed"), &*summary)
        );
    }
    // A program at the most it may have cannot pass a larger timeout: it
    // is not told to. One under it is, as a foreground run is.
    let line = |id: &str| {
        let result = of(id).result.unwrap();
        let stopped = result.lines().find(|l| l.starts_with("[stopped:"));
        stopped.unwrap().to_string()
    };
    assert!(!line("c2").contains("larger timeout"), "{}", line("c2"));
    assert!(line("c2").contains("do less per run"), "{}", line("c2"));
    assert!(
        line("c3").contains("pass a larger timeout"),
        "{}",
        line("c3")
    );
}

/// A foreground run's deadline line reads as it always did, at the most it
/// may have too.
#[tokio::test]
async fn a_foreground_runs_deadline_line_is_unchanged() {
    let caps = crate::VmCaps::default().with_timeout(Duration::from_secs(1));
    let code = super::code_over(Tools::new(), &[]).with_caps(caps);
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let out = run_in(&code, "while (true) {}", json!({}), &c).await;
    let own = super::own_lines(&out.content);
    assert_eq!(
        own,
        ["[stopped: the run hit its 1s deadline -- pass a larger timeout or do less per run]"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn more_programs_than_the_cap_are_refused_at_once() {
    let slow = probe("Slow", true, 500);
    let (bg, inbox) = background(Duration::from_secs(60));
    let code = code_with(Tools::from_iter([arc(&slow)]), &bg);
    for _ in 0..MAX_BACKGROUND_PROGRAMS {
        let out = in_background(&code, "await tools.Slow({})").await;
        assert!(!out.is_error, "{}", out.content);
    }
    let out = in_background(&code, "await tools.Slow({})").await;
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("at most 2 at once") && out.content.contains("c1, c2"),
        "{}",
        out.content
    );
    all_ended(&bg).await;
    assert_eq!(inbox.lock().unwrap().len(), MAX_BACKGROUND_PROGRAMS);
    // A seat freed is a seat again.
    let out = in_background(&code, "return 1").await;
    assert!(out.content.contains("c3"), "{}", out.content);
    all_ended(&bg).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_code_stops_a_program_and_its_result_never_arrives() {
    let stuck = probe("Stuck", true, 30_000);
    let (bg, inbox) = background(Duration::from_secs(60));
    let code = code_with(Tools::from_iter([arc(&stuck)]), &bg);
    in_background(&code, "await tools.Stuck({}); return 'never'").await;
    let stop = StopCodeTool::new(bg.clone());
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let out = stop.execute(input(json!({"id": "c1"})), &c).await.unwrap();
    assert_eq!(out.content, "Stopped Code program c1.");
    all_ended(&bg).await;
    assert!(inbox.lock().unwrap().is_empty());
    let out = stop.execute(input(json!({"id": "c9"})), &c).await.unwrap();
    assert_eq!(
        out.content,
        "No Code program c9 runs in the background (none runs now)."
    );
}

/// StopCode is a stop for good: a call the program has running side by
/// side (a subagent's) is told so before its stop comes, and ends its work
/// instead of keeping it to go on with.
#[tokio::test(flavor = "multi_thread")]
async fn stop_code_is_a_final_stop_for_the_programs_calls() {
    let member = Member::new();
    let (bg, _) = background(Duration::from_secs(60));
    let code = code_with(
        Tools::from_iter([haest_core::ToolRef::from(member.clone())]),
        &bg,
    );
    in_background(&code, "await tools.mcp__s__member({})").await;
    while member.running() < 1 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let stop = StopCodeTool::new(bg.clone());
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    stop.execute(input(json!({"id": "c1"})), &c).await.unwrap();
    all_ended(&bg).await;
    assert_eq!(member.finals(), [true]);
}

/// A stop that lands as the program ends wins: StopCode said it stopped
/// the program, so its result does not arrive after all.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_stopped_as_it_ends_is_not_delivered() {
    let (bg, inbox) = background(Duration::from_secs(60));
    let (seat, _) = bg.start(haest_core::run::Recorder::off()).unwrap();
    assert!(bg.stop("c1"), "it runs: stopped");
    bg.deliver(seat, "late".into()).await;
    assert!(inbox.lock().unwrap().is_empty(), "{inbox:?}");
    assert!(bg.idle());
    // One that ended first is delivered, and a stop after says so.
    let (seat, _) = bg.start(haest_core::run::Recorder::off()).unwrap();
    bg.deliver(seat, "in time".into()).await;
    assert!(!bg.stop("c2"), "it has ended: nothing to stop");
    assert_eq!(*inbox.lock().unwrap(), ["in time"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_all_stops_every_program_unheard() {
    let stuck = probe("Stuck", true, 30_000);
    let (bg, inbox) = background(Duration::from_secs(60));
    let code = code_with(Tools::from_iter([arc(&stuck)]), &bg);
    in_background(&code, "await tools.Stuck({})").await;
    in_background(&code, "await tools.Stuck({})").await;
    assert_eq!(bg.stop_all(), 2);
    all_ended(&bg).await;
    assert!(bg.idle());
    assert!(inbox.lock().unwrap().is_empty());
}

/// A picture see() puts up has no way to the model from the background:
/// the message says so, and where to look.
#[tokio::test(flavor = "multi_thread")]
async fn pictures_from_the_background_are_named_not_shown() {
    let (bg, inbox) = background(Duration::from_secs(60));
    let read = haest_core::ToolRef::new(haest_tools::ReadTool::default());
    let code = code_with(Tools::from_iter([read]), &bg);
    let ws = MemWorkspace::from_files([("/p/shot.png", [0x89, 0x50, 0x4e, 0x47, 0, 0, 0, 0])]);
    let extra = json!({"run_in_background": true});
    let program = "await see({ images: [{ path: 'shot.png' }] }); return 'seen'";
    run_in(&code, program, extra, &ctx(ws)).await;
    all_ended(&bg).await;
    let said = inbox.lock().unwrap().join("\n");
    assert!(
        said.ends_with("[see() put up 1 picture(s); none reaches you from the background: Read their files to look]"),
        "{said}"
    );
}

/// A priced tool's spend is on the conversation's ledger, as a foreground
/// call's is when its turn takes the result.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_programs_tools_spent_is_charged_to_the_ledger() {
    let mut priced = Probe::new("Priced", true, 0);
    priced.answer.cost_usd = Some(0.25);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let (bg, _inbox) = background(Duration::from_secs(60));
    let bg = bg.with_ledger(ledger.clone());
    let code = code_with(Tools::from_iter([arc(&Arc::new(priced))]), &bg);
    in_background(&code, "await tools.Priced({}); await tools.Priced({})").await;
    all_ended(&bg).await;
    assert!((ledger.usd() - 0.5).abs() < 1e-9, "{}", ledger.usd());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_tool_with_a_background_reads_or_takes_run_in_background() {
    let plain = CodeTool::new(Vec::<String>::new(), Tools::new());
    assert!(
        plain.parameters()["properties"]
            .get("run_in_background")
            .is_none()
    );
    assert!(!plain.description().contains("run_in_background"));
    // Passed all the same, it is a field the tool does not name: run in the foreground.
    let c = ctx(MemWorkspace::from_files::<&str, &str>([]));
    let out = run_in(&plain, "return 2", json!({"run_in_background": true}), &c).await;
    assert_eq!(printed(&out.content), "→ 2");

    let (bg, _inbox) = background(Duration::from_secs(30 * 60));
    let code = CodeTool::new(Vec::<String>::new(), Tools::new()).with_background(bg);
    let params = code.parameters();
    assert_eq!(
        params["properties"]["run_in_background"]["type"],
        json!("boolean")
    );
    let timeout = params["properties"]["timeout"]["description"].to_string();
    assert!(timeout.contains("1800000 in the background"), "{timeout}");
    let said = code.description();
    assert!(said.contains("`run_in_background: true`"), "{said}");
    assert!(said.contains("30 min"), "{said}");
    assert!(said.contains("StopCode"), "{said}");
}
