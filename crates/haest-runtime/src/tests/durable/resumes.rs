//! Which turn a resumed session goes on with, in a session file whose
//! turns were not all durable, or ended another way than on their own: a
//! plain turn killed mid-tool before a durable one, a turn the human
//! interrupted, plain turns that went past a stopped durable one, and a
//! run whose input never landed.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use haest_core::{
    LoopEvent, ResolvedModel, StopReason,
    error::BoxError,
    fs::{Fs, FsRef, MemFs},
    provider::ModelError,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::ToolContext,
};
use haest_mods::{Before, Mod, ModEnv, ModToolCall};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

fn settings(durable: bool) -> Settings {
    Settings {
        durable,
        approvals: false,
        tools: BuiltinTools {
            write: true,
            ..BuiltinTools::NONE
        },
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// A mod whose Write calls hang (the process dies mid-tool) while `on`.
#[derive(Clone, Default)]
pub(super) struct HangWrites {
    on: Arc<AtomicBool>,
    hung: Arc<Notify>,
    started: Arc<Mutex<usize>>,
    /// The human's Esc, pressed as a Write starts.
    abort: Arc<Mutex<Option<haest_core::AgentControl>>>,
    /// A Write waits until its turn is stopped, then runs.
    until_stopped: Arc<AtomicBool>,
}

#[async_trait]
impl Mod for HangWrites {
    fn name(&self) -> &str {
        "hang-writes"
    }

    async fn tool_before(
        &self,
        call: &ModToolCall,
        ctx: &ToolContext,
        _: &ModEnv,
    ) -> Result<Before, BoxError> {
        if call.name == "Write" {
            *self.started.lock().unwrap() += 1;
            if let Some(control) = self.abort.lock().unwrap().take() {
                control.abort();
            }
            if self.until_stopped.load(Ordering::SeqCst) {
                self.hung.notify_one();
                ctx.cancel().cancelled().await;
            } else if self.on.load(Ordering::SeqCst) {
                self.hung.notify_one();
                std::future::pending::<()>().await;
            }
        }
        Ok(Before::Pass)
    }
}

/// A conversation over `fs`, its turns durable or not, its model resolved
/// by `models`, its Write calls held as `hang` says, resuming as `resume`
/// says.
pub(super) async fn built(
    fs: &Arc<MemFs>,
    durable: bool,
    models: impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static,
    hang: &HangWrites,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    built_over(fs.clone(), durable, models, hang, resume).await
}

/// [`built`] over any disk.
pub(super) async fn built_over(
    fs: impl Into<FsRef>,
    durable: bool,
    models: impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static,
    hang: &HangWrites,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    let ui = Arc::new(Recorded::default());
    let inputs = RuntimeInputs::new(settings(durable), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(models)
        .with_mod(hang.clone());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    let rt = build(inputs, ui.clone(), Deny, opts).await.unwrap();
    (rt, ui)
}

/// A turn on `input` killed as its Write `call` (an id and the call's
/// input) runs, in the conversation over `fs` its turns durable or not and
/// resuming as `resume` says, with the session file flushed: its session
/// id. `hang` holds that Write until its process dies.
pub(super) async fn killed_mid_write(
    fs: &Arc<MemFs>,
    hang: &HangWrites,
    (durable, resume): (bool, Resume),
    call: (&str, Value),
    input: &str,
) -> String {
    hang.on.store(true, Ordering::SeqCst);
    let model = ScriptedProvider::new([tool_answer(&[(call.0, "Write", call.1)])]);
    let (mut rt, _) = built(fs, durable, model.resolver(), hang, resume).await;
    let id = rt.session_id();
    let mut sink = |_: LoopEvent| {};
    tokio::select! {
        end = rt.human_turn(input, &mut sink) => panic!("ended: {end:?}"),
        () = hang.hung.notified() => {}
    }
    rt.hooks().flush().await;
    hang.on.store(false, Ordering::SeqCst);
    id
}

async fn session_text(fs: &Arc<MemFs>, id: &str) -> String {
    fs.read_to_string(&Path::new("/data/sessions").join(format!("{id}.jsonl")))
        .await
        .unwrap()
}

/// A durable turn that starts in a session whose file holds an earlier
/// call with no result (a plain turn killed mid-tool; replay answers it in
/// memory only) goes on where it stopped when resumed.
#[tokio::test]
async fn a_durable_turn_after_an_earlier_killed_plain_turn_resumes() {
    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    let write = |n: &str| json!({"file_path": format!("/w/{n}.txt"), "content": n});

    // 1. A plain (not durable) turn, killed while its Write runs.
    let plain = (false, Resume::New);
    let id = killed_mid_write(&fs, &hang, plain, ("call-1", write("one")), "first").await;

    // 2. Resumed with durable turns on: a new durable turn, killed mid-Write too.
    hang.on.store(true, Ordering::SeqCst);
    let m2 = ScriptedProvider::new([tool_answer(&[("call-2", "Write", write("two"))])]);
    let (mut rt, _) = built(&fs, true, m2.resolver(), &hang, Resume::Id(id.clone())).await;
    assert_eq!(rt.unfinished_turn(), None);
    let mut sink = |_: LoopEvent| {};
    tokio::select! {
        end = rt.human_turn("second", &mut sink) => panic!("ended: {end:?}"),
        () = hang.hung.notified() => {}
    }
    rt.hooks().flush().await;
    drop(rt);
    hang.on.store(false, Ordering::SeqCst);

    // 3. Resumed again: the durable turn goes on where it stopped.
    let m3 = ScriptedProvider::new([text_answer("done")]);
    let (mut rt, ui) = built(&fs, true, m3.resolver(), &hang, Resume::Id(id.clone())).await;
    assert!(rt.unfinished_turn().is_some(), "the durable turn stopped");
    let input = rt.next_agent_turn().expect("it goes on first");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    rt.hooks().flush().await;
    assert_eq!(
        (end.stop_reason, end.error.clone()),
        (StopReason::EndTurn, None),
        "ui said: {:?}\nfile:\n{}",
        ui.warnings(),
        session_text(&fs, &id).await
    );
}

/// A turn the human interrupted ended: a later resume does not go on with
/// it on its own, and asks the model nothing before the human says something.
#[tokio::test]
async fn a_turn_the_human_interrupted_is_not_gone_on_with_on_resume() {
    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    let write = json!({"file_path": "/w/a.txt", "content": "a"});
    let first = ScriptedProvider::new([tool_answer(&[("call-1", "Write", write)])]);
    let (mut rt, _) = built(&fs, true, first.resolver(), &hang, Resume::New).await;
    let id = rt.session_id();
    // The human's Esc / Ctrl-C while the Write runs.
    *hang.abort.lock().unwrap() = Some(rt.agent().control());
    let end = rt.human_turn("do the thing", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::Aborted);
    rt.hooks().flush().await;
    drop(rt);

    let second = ScriptedProvider::new([text_answer("went on")]);
    let (mut rt, _) = built(&fs, true, second.resolver(), &hang, Resume::Id(id)).await;
    let goes_on = rt.next_agent_turn();
    if let Some(input) = &goes_on {
        let _ = rt.run(input, &mut |_: LoopEvent| {}).await;
    }
    assert_eq!(
        (goes_on, second.requests().len()),
        (None, 0),
        "the interrupted turn went on by itself, and asked the model"
    );
}

/// A session closed while its durable turn runs (a host shutting down) is
/// not the human's interrupt: the turn stays one a resume goes on with, as
/// after a kill.
#[cfg(feature = "session")]
#[tokio::test]
async fn a_turn_its_session_closed_on_is_gone_on_with_on_resume() {
    use haest_session::{Hub, Input, start};

    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    hang.until_stopped.store(true, Ordering::SeqCst);
    let write = json!({"file_path": "/w/a.txt", "content": "a"});
    let first = ScriptedProvider::new([tool_answer(&[("call-1", "Write", write)])]);
    let (rt, _) = built(&fs, true, first.resolver(), &hang, Resume::New).await;
    let id = rt.session_id();
    let session = start(rt, Hub::new("s"));
    let closer = async {
        hang.hung.notified().await;
        session.close().await;
    };
    let (turn, ()) = tokio::join!(session.turn(Input::human("do the thing")), closer);
    assert!(
        turn.is_err() || turn.is_ok_and(|end| end.stop_reason == StopReason::Aborted),
        "the turn was stopped"
    );

    hang.until_stopped.store(false, Ordering::SeqCst);
    let second = ScriptedProvider::new([text_answer("went on")]);
    let (mut rt, _) = built(&fs, true, second.resolver(), &hang, Resume::Id(id)).await;
    let input = rt.next_agent_turn().expect("the closed-on turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(
        second.requests().len(),
        1,
        "one model call, for its next step"
    );
}

/// A durable turn that stopped part way, then plain turns (durable off)
/// went past it: a later durable resume does not call the old turn
/// unfinished.
#[tokio::test]
async fn a_stopped_durable_turn_plain_turns_went_past_is_not_unfinished() {
    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    let write = json!({"file_path": "/w/a.txt", "content": "a"});
    let durable = (true, Resume::New);
    let id = killed_mid_write(&fs, &hang, durable, ("call-1", write), "first").await;

    // Resumed with durable off: a whole plain turn.
    let m2 = ScriptedProvider::new([text_answer("two")]);
    let (mut rt, _) = built(&fs, false, m2.resolver(), &hang, Resume::Id(id.clone())).await;
    let end = rt.human_turn("second", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.hooks().flush().await;
    drop(rt);

    let m3 = ScriptedProvider::new([text_answer("three")]);
    let (rt, _) = built(&fs, true, m3.resolver(), &hang, Resume::Id(id.clone())).await;
    assert_eq!(
        rt.unfinished_turn().map(ToString::to_string),
        None,
        "the conversation went past that turn:\n{}",
        session_text(&fs, &id).await
    );
}

/// The `run` record landed and the input did not: the turn never began,
/// so a resume has nothing to go on with, and no error.
#[tokio::test]
async fn a_run_whose_input_never_landed_is_not_a_turn_to_go_on_with() {
    let fs = Arc::new(MemFs::new());
    let hang = HangWrites::default();
    let m1 = ScriptedProvider::new([text_answer("one")]);
    let (mut rt, _) = built(&fs, true, m1.resolver(), &hang, Resume::New).await;
    let id = rt.session_id();
    let end = rt.human_turn("first", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.hooks().flush().await;
    drop(rt);
    // The process dies right after the next turn's `run` record landed.
    let path = Path::new("/data/sessions").join(format!("{id}.jsonl"));
    let run = format!(
        "{{\"type\":\"run\",\"t\":9,\"key\":\"{id}/2\",\"inputHash\":\"00\",\"base\":2}}\n"
    );
    fs.append(&path, run.as_bytes()).await.unwrap();

    let m2 = ScriptedProvider::new([text_answer("two")]);
    let (mut rt, ui) = built(&fs, true, m2.resolver(), &hang, Resume::Id(id)).await;
    let goes_on = rt.next_agent_turn();
    let end = match &goes_on {
        Some(input) => Some(rt.run(input, &mut |_: LoopEvent| {}).await),
        None => None,
    };
    assert!(
        end.as_ref().is_none_or(|e| e.error.is_none()),
        "{end:?}; ui said: {:?}",
        ui.warnings()
    );
}
