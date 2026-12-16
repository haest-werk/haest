//! A durable turn's Code program of subagents in a built conversation: the
//! process dies while one subagent still works and two have answered. The
//! resumed session runs the program again from the start, and only the one
//! cut off is asked again: the others answer from their own runs. A program
//! in the background is taken on by the resumed session, and its result
//! reaches main.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, LoopEvent, Message, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    ResolvedModel, StopReason,
    fs::MemFs,
    provider::ModelError,
    testing::{task_notifications, text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::agents::{count, records, snapshot};
use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// Main answers from its script (then "done"); a subagent answers
/// `found <brief>`, but one whose brief is `slow` waits until it is
/// stopped when `hang` says so. Each subagent's brief is kept, in the
/// order asked.
#[derive(Clone)]
struct Briefs {
    main: Arc<Mutex<VecDeque<AssistantMessage>>>,
    hang: bool,
    asked: Arc<Mutex<Vec<String>>>,
    hung: Arc<Notify>,
}

impl Briefs {
    fn new(main: impl IntoIterator<Item = AssistantMessage>, hang: bool) -> Self {
        Self {
            main: Arc::new(Mutex::new(main.into_iter().collect())),
            hang,
            asked: Arc::default(),
            hung: Arc::default(),
        }
    }

    fn resolver(
        &self,
    ) -> impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static {
        let model = self.clone();
        move |_: &str| Ok(ResolvedModel::new(model.clone(), "m"))
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Provider for Briefs {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if !req.system.contains("# You are a subagent") {
            let next = self.main.lock().unwrap().pop_front();
            let next = next.unwrap_or_else(|| text_answer("done"));
            return Box::pin(stream::once(async move { ProviderEvent::Done(next) }));
        }
        let brief = (req.messages.iter())
            .find_map(|m| match m {
                Message::User(u) => ["alpha", "beta", "slow"]
                    .into_iter()
                    .find(|b| u.content.contains(b)),
                _ => None,
            })
            .unwrap_or("?");
        self.asked.lock().unwrap().push(brief.to_string());
        if brief == "slow" && self.hang {
            self.hung.notify_one();
            let cancel = req.cancel.clone();
            return Box::pin(stream::once(async move {
                cancel.cancelled().await;
                let mut stopped = AssistantMessage::start("scripted", "m");
                stopped.stop_reason = StopReason::Aborted;
                ProviderEvent::Done(stopped)
            }));
        }
        let answer = text_answer(&format!("found {brief}"));
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

/// Durable turns, Code that may call Agent (in the background too, with
/// `background`), sessions under `/data`.
fn settings(background: bool) -> Settings {
    settings_with(background, true)
}

/// [`settings`], with durable turns only when `durable` says so.
fn settings_with(background: bool, durable: bool) -> Settings {
    Settings {
        durable,
        code: true,
        code_tools: vec!["Agent".into()],
        code_background: background,
        agents: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

async fn built(
    fs: &Arc<MemFs>,
    model: &Briefs,
    background: bool,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    built_with(fs, model, settings(background), resume).await
}

async fn built_with(
    fs: &Arc<MemFs>,
    model: &Briefs,
    settings: Settings,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    let ui = Arc::new(Recorded::default());
    let inputs =
        RuntimeInputs::new(settings, World::files(fs.clone())).with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    let rt = build(inputs, ui.clone(), Deny, opts).await.unwrap();
    (rt, ui)
}

/// The program: three subagents side by side, their answers joined.
const FAN: &str = "const r = await Promise.all(['alpha', 'beta', 'slow'].map((p) => tools.Agent({ description: p, prompt: p }))); return r.join(' | ')";

/// Main's call of Code on [`FAN`], in the background or not.
fn fan(background: bool) -> AssistantMessage {
    let input =
        json!({"code": FAN, "description": "three scouts", "run_in_background": background});
    tool_answer(&[("call-1", "Code", input)])
}

/// The inner calls the session file says ended ok.
fn ended(session: &[Value]) -> usize {
    count(session, |r| {
        r["state"]["inner"] == "end" && r["state"]["ok"] == true
    })
}

/// Once the slow subagent waits and the session file holds the other two
/// inner calls' ends.
async fn two_answered_one_waits(fs: &MemFs, model: &Briefs, session: &str) {
    let ready = async {
        model.hung.notified().await;
        while ended(&records(fs, session).await) < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), ready)
        .await
        .expect("two subagents answered and one waits");
}

/// The text of every message the session file holds.
fn texts(session: &[Value]) -> Vec<String> {
    (session.iter())
        .filter_map(|r| r["message"]["content"].as_str().map(String::from))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_turns_program_asks_no_subagent_that_answered_again() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(false)], true);
    let (mut rt, _) = built(&fs, &first, false, Resume::New).await;
    let id = rt.session_id();
    let session = format!("/data/sessions/{id}.jsonl");
    let disk = {
        let mut sink = |_: LoopEvent| {};
        let turn = rt.human_turn("go", &mut sink);
        tokio::pin!(turn);
        tokio::select! {
            end = &mut turn => panic!("the turn ended: {end:?}"),
            () = two_answered_one_waits(&fs, &first, &session) => {}
        }
        // The process is killed here: what is on disk is all a resume has.
        snapshot(&fs).await
    };
    rt.shut_down().await;
    drop(rt);

    let second = Briefs::new([text_answer("thanks")], false);
    let (mut rt, _) = built(&disk, &second, false, Resume::Id(id.clone())).await;
    let input = rt.next_agent_turn().expect("the killed turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.shut_down().await;
    assert_eq!(second.asked(), ["slow"], "only the one cut off is asked");
    let saved = records(&disk, &session).await;
    let code_result = (saved.iter())
        .filter(|r| r["message"]["toolCallId"] == "call-1")
        .filter_map(|r| r["message"]["content"].as_str())
        .next_back()
        .expect("the Code call's result")
        .to_string();
    for found in ["found alpha", "found beta", "found slow"] {
        assert!(code_result.contains(found), "{found}: {code_result}");
    }
}

/// The suspend twin: a host that suspends the turn (a supervisor's SIGINT,
/// a closing session) leaves the Code call open, as a kill does, so the
/// resume runs the program again and asks only the subagent cut off. The
/// human's interrupt still answers the call.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_turns_program_asks_no_subagent_that_answered_again() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(false)], true);
    let (mut rt, _) = built(&fs, &first, false, Resume::New).await;
    let id = rt.session_id();
    let session = format!("/data/sessions/{id}.jsonl");
    let control = rt.agent().control();
    {
        let mut sink = |_: LoopEvent| {};
        let turn = rt.human_turn("go", &mut sink);
        tokio::pin!(turn);
        tokio::select! {
            end = &mut turn => panic!("the turn ended: {end:?}"),
            () = two_answered_one_waits(&fs, &first, &session) => {}
        }
        control.suspend();
        assert_eq!(turn.await.stop_reason, StopReason::Aborted);
    }
    rt.shut_down().await;
    drop(rt);
    let answered = |r: &Value| r["message"]["toolCallId"] == "call-1";
    let saved = records(&fs, &session).await;
    assert_eq!(count(&saved, answered), 0, "the Code call stays open");

    let second = Briefs::new([text_answer("thanks")], false);
    let (mut rt, _) = built(&fs, &second, false, Resume::Id(id.clone())).await;
    let input = rt.next_agent_turn().expect("the suspended turn goes on");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.shut_down().await;
    assert_eq!(second.asked(), ["slow"], "only the one cut off is asked");
    let saved = records(&fs, &session).await;
    let code_result = (saved.iter())
        .filter(|r| answered(r))
        .filter_map(|r| r["message"]["content"].as_str())
        .next_back()
        .expect("the Code call's result")
        .to_string();
    for found in ["found alpha", "found beta", "found slow"] {
        assert!(code_result.contains(found), "{found}: {code_result}");
    }
}

/// The human's interrupt of the same turn answers the Code call: the turn
/// ended, and nothing goes on with the program.
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_turns_program_is_answered_not_left_open() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(false)], true);
    let (mut rt, _) = built(&fs, &first, false, Resume::New).await;
    let session = format!("/data/sessions/{}.jsonl", rt.session_id());
    let control = rt.agent().control();
    {
        let mut sink = |_: LoopEvent| {};
        let turn = rt.human_turn("go", &mut sink);
        tokio::pin!(turn);
        tokio::select! {
            end = &mut turn => panic!("the turn ended: {end:?}"),
            () = two_answered_one_waits(&fs, &first, &session) => {}
        }
        control.abort();
        assert_eq!(turn.await.stop_reason, StopReason::Aborted);
    }
    rt.shut_down().await;
    let saved = records(&fs, &session).await;
    let stopped = |r: &Value| {
        r["message"]["toolCallId"] == "call-1"
            && (r["message"]["content"].as_str())
                .is_some_and(|c| c.contains("[stopped: interrupted]"))
    };
    assert_eq!(count(&saved, stopped), 1, "the Code call is answered");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_killed_sessions_program_in_the_background_is_taken_on_and_main_hears_it() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(true), text_answer("started")], true);
    let (mut rt, _) = built(&fs, &first, true, Resume::New).await;
    let id = rt.session_id();
    let session = format!("/data/sessions/{id}.jsonl");
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    two_answered_one_waits(&fs, &first, &session).await;
    // The process is killed here.
    let disk = snapshot(&fs).await;
    rt.shut_down().await;
    drop(rt);

    let second = Briefs::new([text_answer("noted")], false);
    let (mut rt, ui) = built(&disk, &second, true, Resume::Id(id.clone())).await;
    let infos = ui.infos();
    assert!(
        infos.iter().any(|i| i.contains("Code program c1 goes on")),
        "{infos:?}"
    );
    let programs = rt.background_code().unwrap().clone();
    tokio::time::timeout(Duration::from_secs(10), programs.stopped())
        .await
        .expect("the program ends");
    let mut turns = 0;
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
        turns += 1;
    }
    rt.shut_down().await;
    assert_eq!(turns, 1, "main hears it once");
    assert_eq!(second.asked(), ["slow"], "only the one cut off is asked");
    let saved = records(&disk, &session).await;
    let heard = (texts(&saved).iter())
        .flat_map(|t| task_notifications(t))
        .find(|n| n.task_id == "c1" && n.status.as_deref() == Some("completed"));
    // Its description survived the kill.
    assert!(
        heard
            .as_ref()
            .is_some_and(|n| n.summary.ends_with("three scouts")),
        "{heard:?}"
    );
    let heard = heard.and_then(|n| n.result);
    let heard = heard.expect("main heard the program's result");
    for found in ["found alpha", "found beta", "found slow"] {
        assert!(heard.contains(found), "{found}: {heard}");
    }
    let done_with = |r: &Value| r["state"]["inner"] == "background_end";
    assert_eq!(count(&saved, done_with), 1, "taken in: done with");
}

/// A session resumed with `code_background` or `durable` off does not take
/// its programs on, and says so: the model was told a result would arrive.
/// One with nothing left on record says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_with_the_setting_off_says_which_programs_it_leaves() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(true), text_answer("started")], true);
    let (mut rt, _) = built(&fs, &first, true, Resume::New).await;
    let id = rt.session_id();
    let session = format!("/data/sessions/{id}.jsonl");
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    two_answered_one_waits(&fs, &first, &session).await;
    // The process is killed here.
    let disk = snapshot(&fs).await;
    rt.shut_down().await;
    drop(rt);

    let left = |warnings: &[String], setting: &str| {
        let about = |w: &&String| w.contains("Code program c1") && w.contains(setting);
        warnings.iter().filter(about).count()
    };
    for (background, durable, setting) in [
        (false, true, "`code_background`"),
        (true, false, "`durable`"),
        (false, false, "`durable`"),
    ] {
        let again = snapshot(&disk).await;
        let second = Briefs::new([], false);
        let settings = settings_with(background, durable);
        let (rt, ui) = built_with(&again, &second, settings, Resume::Id(id.clone())).await;
        let warnings = ui.warnings();
        assert_eq!(left(&warnings, setting), 1, "{setting}: {warnings:?}");
        assert!(
            rt.background_code()
                .is_none_or(haest_code::BackgroundCode::idle)
        );
        rt.shut_down().await;
    }

    // Both on: taken on, nothing to warn of.
    let second = Briefs::new([], false);
    let (rt, ui) = built(&disk, &second, true, Resume::Id(id.clone())).await;
    let warnings = ui.warnings();
    assert!(
        !warnings.iter().any(|w| w.contains("Code program")),
        "{warnings:?}"
    );
    rt.shut_down().await;
}

/// A program's deadline is a stop for good: the subagent it cut off is
/// stopped, not suspended, and its call's record says it does not come
/// back, so no resume waits for it. What it had spent is not lost with it.
#[tokio::test(flavor = "multi_thread")]
async fn a_programs_deadline_stops_its_subagent_for_good() {
    let fs = Arc::new(MemFs::new());
    let input = json!({"code": FAN, "timeout": 1000});
    let first = Briefs::new([tool_answer(&[("call-1", "Code", input)])], true);
    let (mut rt, _) = built(&fs, &first, false, Resume::New).await;
    let session = format!("/data/sessions/{}.jsonl", rt.session_id());
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.shut_down().await;
    let saved = records(&fs, &session).await;
    let said = |what: &str| count(&saved, |r| r["state"]["agent"] == what);
    assert_eq!(
        (said("started"), said("handed"), said("suspended")),
        (3, 3, 0),
        "each call has its answer: none comes back"
    );
    let timed_out = |r: &Value| {
        r["message"]["toolCallId"] == "call-1"
            && (r["message"]["content"].as_str())
                .is_some_and(|c| c.contains("[stopped: the run hit its"))
    };
    assert_eq!(count(&saved, timed_out), 1, "the Code call is answered");
}

/// A program still running when haest quits after its turn ended is done
/// with: the resumed session does not take it on again.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_stopped_at_the_quit_after_an_ended_turn_is_not_taken_on_again() {
    let fs = Arc::new(MemFs::new());
    let first = Briefs::new([fan(true), text_answer("started")], true);
    let (mut rt, _) = built(&fs, &first, true, Resume::New).await;
    let id = rt.session_id();
    let session = format!("/data/sessions/{id}.jsonl");
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    two_answered_one_waits(&fs, &first, &session).await;
    let stopped = rt.shut_down().await;
    assert_eq!(stopped.programs, 1, "stopped for good");
    let disk = snapshot(&fs).await;
    drop(rt);

    let second = Briefs::new([text_answer("noted")], false);
    let (mut rt, ui) = built(&disk, &second, true, Resume::Id(id.clone())).await;
    let infos = ui.infos();
    assert!(
        !infos.iter().any(|i| i.contains("Code program c1 goes on")),
        "{infos:?}"
    );
    assert!(rt.background_code().unwrap().idle());
    assert!(rt.next_agent_turn().is_none(), "main gets no turn for it");
    rt.shut_down().await;
    assert!(second.asked().is_empty(), "{:?}", second.asked());
}
