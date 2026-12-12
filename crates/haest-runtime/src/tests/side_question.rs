//! A side question in a whole conversation: answered from main's messages
//! while its turn runs, through a program's backend too, and nothing of it
//! reaches the history or the stream; what it cost is on the ledger, in the
//! session file's ledger record and in the status. A person's `/btw` asks
//! one without waiting for the turn.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, Message, ModelError, Provider, ProviderEvent, ProviderRequest, ResolvedModel,
    StopReason,
    fs::{Fs, MemFs},
    provider::{ProviderStream, ToolSpec},
    side_question::SideExchange,
    testing::{ScriptedProvider, text_answer},
};
use haest_session::{Backend, Body, Control, Hub, Input, start};
use haest_wire::{Level, Outbound};
use tokio::sync::Notify;

use super::hardcoded;
use crate::{
    BuildOptions, HubUi, Runtime, RuntimeInputs, SlashBackend, World, build, testkit::Deny,
};

/// A model whose turn calls wait until let go or stopped, and whose side
/// questions' calls answer from `side` at once, or, `hangs`, never.
struct Held {
    started: AtomicBool,
    go: Arc<Notify>,
    side: ScriptedProvider,
    hangs: bool,
    side_calls: AtomicUsize,
    /// The tools the turn's call offered.
    turn_tools: Mutex<Vec<ToolSpec>>,
}

/// Whether `req` is a side question's. It sends what the turn sends but for
/// its last message, so only that tells them apart: every turn these tests
/// start is a statement, every side question a question.
fn asks_a_side_question(req: &ProviderRequest) -> bool {
    matches!(req.messages.last(), Some(Message::User(u)) if u.content.trim_end().ends_with('?'))
}

impl Held {
    fn new(side: impl IntoIterator<Item = AssistantMessage>) -> Arc<Self> {
        Arc::new(Self {
            started: AtomicBool::new(false),
            go: Arc::new(Notify::new()),
            side: ScriptedProvider::new(side),
            hangs: false,
            side_calls: AtomicUsize::new(0),
            turn_tools: Mutex::default(),
        })
    }

    fn turn_tools(&self) -> Vec<ToolSpec> {
        self.turn_tools.lock().unwrap().clone()
    }

    /// One whose side questions never answer.
    fn hanging() -> Arc<Self> {
        let mut held = Self::new([]);
        Arc::get_mut(&mut held).unwrap().hangs = true;
        held
    }

    /// Resolves once the turn's call is out.
    async fn turn_started(&self) {
        let wait = async {
            while !self.started.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), wait)
            .await
            .expect("the turn's call never went out");
    }
}

impl Provider for Held {
    fn id(&self) -> &str {
        "held"
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if asks_a_side_question(&req) {
            self.side_calls.fetch_add(1, Ordering::SeqCst);
            if self.hangs {
                return Box::pin(stream::pending());
            }
            return self.side.stream(req);
        }
        *self.turn_tools.lock().unwrap() = req.tools.clone();
        self.started.store(true, Ordering::SeqCst);
        let go = self.go.clone();
        Box::pin(stream::once(async move {
            tokio::select! {
                () = go.notified() => ProviderEvent::Done(text_answer("turn done")),
                () = req.cancel.cancelled() => {
                    let mut m = AssistantMessage::start("held", &req.model);
                    m.stop_reason = StopReason::Aborted;
                    ProviderEvent::Done(m)
                }
            }
        }))
    }
}

/// A conversation over `fs` on `held`, its UI the hub's.
async fn over(fs: &Arc<MemFs>, held: &Arc<Held>, hub: &Hub) -> Runtime<HubUi> {
    let p = held.clone();
    let resolve = move |spec: &str| -> Result<ResolvedModel, ModelError> {
        let model = spec.split_once(':').map_or(spec, |(_, m)| m).to_string();
        Ok(ResolvedModel::new(p.clone(), model))
    };
    let inputs = RuntimeInputs::new(hardcoded(), World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(resolve);
    let ui = HubUi::new(hub.clone());
    build(inputs, ui, Deny, BuildOptions::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_side_question_mid_turn_is_answered_and_charged_to_the_conversation() {
    let fs = Arc::new(MemFs::new());
    let mut side = text_answer("Summarizing, still.");
    side.usage.cost_usd = Some(0.3);
    let held = Held::new([side]);
    let hub = Hub::new("s1");
    let rt = over(&fs, &held, &hub).await;
    let (file, spec) = (rt.session_id(), rt.agent().model_spec().to_string());
    let ledger = rt.agent().deps().shared().ledger().cloned().unwrap();
    let session = start(rt, hub.clone());
    let backend = SlashBackend::new(session.clone(), HubUi::new(hub.clone()), "no exit");

    backend
        .submit(Input::human("summarize the plan"))
        .await
        .unwrap();
    held.turn_started().await;
    let seq = hub.last_seq();
    let earlier = [SideExchange::new("are you there?", "Yes.")];
    let asked = Backend::side_question(&backend, "what are you doing?", &earlier);
    let answered = tokio::time::timeout(Duration::from_secs(5), asked).await;
    let answer = answered.expect("it waited for the turn").unwrap();
    assert_eq!(answer.response, "Summarizing, still.");
    assert_eq!(answer.model_spec, spec);
    assert_eq!(hub.last_seq(), seq, "no frame in the stream");
    let charged = || (ledger.usd(), ledger.unpriced_tokens());
    assert_eq!(charged(), (0.3, 0), "on the ledger at once, mid-turn");

    let sent = &held.side.requests()[0];
    assert!(!sent.tools.is_empty());
    assert_eq!(
        sent.tools,
        held.turn_tools(),
        "the turn's tools, so its cache is read"
    );
    assert!(!sent.system.is_empty(), "the conversation's system prompt");
    let first = &sent.messages[0];
    assert!(matches!(first, Message::User(u) if u.content.contains("summarize the plan")));
    let last = sent.messages.last().unwrap();
    assert!(matches!(last, Message::User(u) if u.content.contains("what are you doing?")));

    held.go.notify_one();
    session.idle().await;
    let (usd, tokens) = charged();
    assert!(
        usd == 0.3 && tokens > 0,
        "the turn's own call too: {usd} {tokens}"
    );
    let status = backend.snapshot().await.unwrap();
    assert_eq!(status.usd, Some(0.3), "the turn's end status carries it");
    session.close().await;
    let path = Path::new("/data/sessions").join(format!("{file}.jsonl"));
    let saved = fs.read_to_string(&path).await.unwrap();
    assert!(saved.contains("summarize the plan"), "{saved}");
    assert!(!saved.contains("what are you doing?"), "{saved}");
    assert!(!saved.contains("Summarizing, still."), "{saved}");
    let records = saved
        .lines()
        .rev()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap());
    let kept_usd = records.filter_map(|r| r["ledger"]["usd"].as_f64()).next();
    assert_eq!(kept_usd, Some(0.3), "a resume restores the spend");
}

/// A person's `/btw` from a program's backend is answered while the turn
/// runs: the answer is a line for the person, and the turn never takes it.
#[tokio::test]
async fn a_persons_btw_is_answered_while_the_turn_runs() {
    let fs = Arc::new(MemFs::new());
    let held = Held::new([text_answer("Halfway there.")]);
    let hub = Hub::new("s1");
    let rt = over(&fs, &held, &hub).await;
    let session = start(rt, hub.clone());
    let backend = SlashBackend::new(session.clone(), HubUi::new(hub.clone()), "no exit");

    backend.submit(Input::human("work on it")).await.unwrap();
    held.turn_started().await;
    let mut sub = hub.subscribe(hub.last_seq());
    let asked = backend.submit(Input::human("/btw how far along?"));
    tokio::time::timeout(Duration::from_secs(5), asked)
        .await
        .expect("it waited for the turn")
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(5), sub.recv())
        .await
        .unwrap()
        .unwrap();
    let said = matches!(&frame.body,
        Body::Wire(Outbound::Notice { level: Level::Info, text }) if text == "Halfway there.");
    assert!(said, "{frame:?}");
    assert_eq!(held.side.requests()[0].tools, held.turn_tools());

    held.go.notify_one();
    session.idle().await;
    let kept = format!("{:?}", backend.history().await.unwrap().messages);
    assert!(!kept.contains("how far along?"), "{kept}");
    session.close().await;
}

/// A person's `/btw` is a slash command like the others: an interrupt
/// gives it up, its model call with it, and the person is told. One
/// interrupt gives up every command started before it, and none started
/// after.
#[tokio::test]
async fn an_interrupt_gives_up_every_btw_started_before_it() {
    let fs = Arc::new(MemFs::new());
    let held = Held::hanging();
    let hub = Hub::new("s1");
    let rt = over(&fs, &held, &hub).await;
    let session = start(rt, hub.clone());
    let backend = SlashBackend::new(session.clone(), HubUi::new(hub.clone()), "no exit");
    let backend = Arc::new(backend);
    let btw = |question: &'static str| {
        let backend = backend.clone();
        tokio::spawn(async move { backend.turn(Input::human(question)).await })
    };
    let calls_out = |n: usize| {
        let held = held.clone();
        async move {
            while held.side_calls.load(Ordering::SeqCst) < n {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    };

    let (first, second) = (btw("/btw still there?"), btw("/btw and now?"));
    within(calls_out(2)).await;
    let mut sub = hub.subscribe(hub.last_seq());
    backend.control(Control::Interrupt).await.unwrap();
    for asked in [first, second] {
        let ended = within(asked).await.unwrap().unwrap();
        assert_eq!(ended.stop_reason, StopReason::Aborted, "interrupted");
    }
    let told = within(sub.recv()).await.unwrap();
    let warned = matches!(
        &told.body,
        Body::Wire(Outbound::Notice {
            level: Level::Warning,
            ..
        })
    );
    assert!(warned, "{told:?}");

    let after = btw("/btw one more?");
    within(calls_out(3)).await;
    let short = tokio::time::timeout(Duration::from_millis(100), after).await;
    assert!(
        short.is_err(),
        "the last interrupt stopped a later /btw too"
    );
    session.close().await;
}

/// What `fut` gives; panics when it has not answered within 5 s.
async fn within<F: IntoFuture>(fut: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .expect("no answer within 5 s")
}
