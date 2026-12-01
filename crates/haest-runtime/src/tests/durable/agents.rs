//! A durable turn's subagents in a built conversation: a turn suspended (a
//! supervisor's SIGINT) suspends its members, and the resumed session goes
//! on with each from its own run, a background one taken on at the start.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use futures::stream;
use haest_core::{
    AssistantMessage, LoopEvent, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    ResolvedModel, StopReason,
    fs::{Fs, MemFs},
    provider::ModelError,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

type Script = Arc<Mutex<VecDeque<Option<AssistantMessage>>>>;

/// Main and its subagents answer from scripts of their own (a subagent's
/// request says so in its system prompt); a `None` waits until its turn is
/// stopped, and counts in `hung`.
#[derive(Clone, Default)]
pub(super) struct Roles {
    main: Script,
    sub: Script,
    hung: Arc<AtomicUsize>,
    pulse: Arc<Notify>,
    sub_asked: Arc<AtomicUsize>,
}

impl Roles {
    pub(super) fn new(
        main: impl IntoIterator<Item = Option<AssistantMessage>>,
        sub: impl IntoIterator<Item = Option<AssistantMessage>>,
    ) -> Self {
        Self {
            main: Arc::new(Mutex::new(main.into_iter().collect())),
            sub: Arc::new(Mutex::new(sub.into_iter().collect())),
            ..Self::default()
        }
    }

    pub(super) fn resolver(
        &self,
    ) -> impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static {
        let model = self.clone();
        move |_: &str| Ok(ResolvedModel::new(model.clone(), "m"))
    }

    /// Once `n` calls wait.
    async fn hung(&self, n: usize) {
        while self.hung.load(Ordering::SeqCst) < n {
            let pulse = self.pulse.notified();
            if self.hung.load(Ordering::SeqCst) >= n {
                return;
            }
            pulse.await;
        }
    }
}

impl Provider for Roles {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let sub = req.system.contains("# You are a subagent");
        if sub {
            self.sub_asked.fetch_add(1, Ordering::SeqCst);
        }
        let script = if sub { &self.sub } else { &self.main };
        let next = script.lock().unwrap().pop_front().flatten();
        if let Some(answer) = next {
            return Box::pin(stream::once(async move { ProviderEvent::Done(answer) }));
        }
        self.hung.fetch_add(1, Ordering::SeqCst);
        self.pulse.notify_waiters();
        let cancel = req.cancel.clone();
        Box::pin(stream::once(async move {
            cancel.cancelled().await;
            let mut stopped = AssistantMessage::start("scripted", "m");
            stopped.stop_reason = StopReason::Aborted;
            ProviderEvent::Done(stopped)
        }))
    }
}

/// Durable turns and subagents, no other tools, sessions under `/data`.
fn settings() -> Settings {
    Settings {
        durable: true,
        approvals: false,
        agents: true,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

async fn built(
    fs: &Arc<MemFs>,
    model: &Roles,
    resume: Resume,
) -> (Runtime<Arc<Recorded>>, Arc<Recorded>) {
    let ui = Arc::new(Recorded::default());
    let inputs =
        RuntimeInputs::new(settings(), World::files(fs.clone())).with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    let rt = build(inputs, ui.clone(), Deny, opts).await.unwrap();
    (rt, ui)
}

/// Main's call that starts subagent "scout-1".
pub(super) fn spawn(background: bool) -> Option<AssistantMessage> {
    let input =
        json!({"description": "scout", "prompt": "find it", "run_in_background": background});
    Some(tool_answer(&[("call-1", "Agent", input)]))
}

pub(super) fn say(text: &str) -> Option<AssistantMessage> {
    Some(text_answer(text))
}

/// The records of the file at `path`, as JSON.
async fn records(fs: &MemFs, path: &str) -> Vec<Value> {
    let text = String::from_utf8(fs.read(path.as_ref()).await.unwrap()).unwrap();
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn count(records: &[Value], what: impl Fn(&Value) -> bool) -> usize {
    records.iter().filter(|r| what(r)).count()
}

/// Run a human turn of `rt` until `waits` model calls wait, then suspend
/// it, as a supervisor's SIGINT does.
pub(super) async fn suspended(rt: &mut Runtime<Arc<Recorded>>, model: &Roles, waits: usize) {
    let control = rt.agent().control();
    let mut sink = |_: LoopEvent| {};
    let turn = rt.human_turn("go", &mut sink);
    tokio::pin!(turn);
    tokio::select! {
        end = &mut turn => panic!("the turn ended: {end:?}"),
        () = model.hung(waits) => {}
    }
    control.suspend();
    assert_eq!(turn.await.stop_reason, StopReason::Aborted);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_turns_foreground_member_goes_on_from_its_own_run() {
    let fs = Arc::new(MemFs::new());
    let first = Roles::new([spawn(false)], [None]);
    let (mut rt, _) = built(&fs, &first, Resume::New).await;
    let id = rt.session_id();
    suspended(&mut rt, &first, 1).await;
    rt.shut_down().await;
    drop(rt);
    let session = records(&fs, &format!("/data/sessions/{id}.jsonl")).await;
    assert_eq!(count(&session, |r| r["state"]["agent"] == "started"), 1);
    let answered = |r: &Value| r["message"]["toolCallId"] == "call-1";
    assert_eq!(count(&session, answered), 0, "the call stays open");
    let own = format!("/data/sessions/{id}.d/runs/1%2Fscout-1.jsonl");
    let child = records(&fs, &own).await;
    assert_eq!(count(&child, |r| r["type"] == "run_end"), 0);

    let second = Roles::new([say("thanks")], [say("found it")]);
    let (mut rt, _) = built(&fs, &second, Resume::Id(id.clone())).await;
    let input = rt.next_agent_turn().expect("the suspended turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    rt.shut_down().await;
    let session = records(&fs, &format!("/data/sessions/{id}.jsonl")).await;
    let found = |r: &Value| answered(r) && r["message"]["content"] == "found it";
    assert_eq!(
        count(&session, found),
        1,
        "the member's answer is the call's"
    );
    let child = records(&fs, &own).await;
    assert_eq!(count(&child, |r| r["type"] == "run"), 1, "one run, gone on");
    assert_eq!(count(&child, |r| r["type"] == "run_end"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_turns_background_member_is_taken_on_by_the_resumed_session() {
    let fs = Arc::new(MemFs::new());
    let first = Roles::new([spawn(true), None], [None]);
    let (mut rt, _) = built(&fs, &first, Resume::New).await;
    let id = rt.session_id();
    suspended(&mut rt, &first, 2).await;
    let stopped = rt.shut_down().await;
    assert_eq!((stopped.subagents, stopped.suspended), (0, 1));
    drop(rt);
    let session = format!("/data/sessions/{id}.jsonl");
    let handed = |r: &Value| r["state"]["agent"] == "handed";
    assert_eq!(count(&records(&fs, &session).await, handed), 0);

    let second = Roles::new([say("on it"), say("noted")], [say("found it")]);
    let (mut rt, ui) = built(&fs, &second, Resume::Id(id.clone())).await;
    let infos = ui.infos();
    assert!(
        infos.iter().any(|i| i.contains("Subagent scout-1 goes on")),
        "{infos:?}"
    );
    assert!(
        rt.subagents()
            .settled(std::time::Duration::from_secs(5))
            .await
    );
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
    }
    rt.shut_down().await;
    assert_eq!(second.sub_asked.load(Ordering::SeqCst), 1);
    let saved = records(&fs, &session).await;
    let told = |r: &Value| {
        let text = r["message"]["content"].as_str().unwrap_or_default();
        text.starts_with("[Agent \"scout-1\" finished]") && text.contains("found it")
    };
    assert_eq!(count(&saved, told), 1, "main hears the answer once");
    assert_eq!(count(&saved, handed), 1);
}
