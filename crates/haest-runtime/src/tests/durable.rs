//! EXPERIMENTAL durable turns (the `durable` setting) in a built
//! conversation: a turn stopped after a tool with side effects ran goes on,
//! in a fresh runtime over the same session file, without running the tool
//! again and with one model call for the step it never took; a turn that
//! ended is not gone on with.

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use futures::stream;
use haest_core::{
    LoopEvent, Provider, ProviderRequest, ProviderStream, ResolvedModel, StopReason,
    error::BoxError,
    fs::{Fs, MemFs},
    provider::ModelError,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::ToolContext,
};
use haest_mods::{Before, Mod, ModEnv, ModToolCall};
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;
use tokio::sync::Notify;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

/// Write on with no approval asked, durable turns, sessions under `/data`.
fn durable() -> Settings {
    Settings {
        durable: true,
        approvals: false,
        tools: BuiltinTools {
            write: true,
            ..BuiltinTools::NONE
        },
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// A model that answers from `script` until its `hang_at`-th call (from 0),
/// which never answers: a process stopped while the model thinks.
#[derive(Clone)]
struct Hangs {
    script: ScriptedProvider,
    hang_at: usize,
    calls: Arc<AtomicUsize>,
    hung: Arc<Notify>,
}

impl Hangs {
    fn resolver(
        &self,
    ) -> impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static {
        let model = self.clone();
        move |_: &str| Ok(ResolvedModel::new(model.clone(), "m"))
    }
}

impl Provider for Hangs {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if self.calls.fetch_add(1, Ordering::SeqCst) == self.hang_at {
            self.hung.notify_one();
            return Box::pin(stream::pending());
        }
        self.script.stream(req)
    }
}

/// Counts the Write calls that start.
#[derive(Clone, Default)]
struct Writes(Arc<Mutex<usize>>);

impl Writes {
    fn count(&self) -> usize {
        *self.0.lock().unwrap()
    }
}

#[async_trait]
impl Mod for Writes {
    fn name(&self) -> &str {
        "writes"
    }

    async fn tool_before(
        &self,
        call: &ModToolCall,
        _: &ToolContext,
        _: &ModEnv,
    ) -> Result<Before, BoxError> {
        if call.name == "Write" {
            *self.0.lock().unwrap() += 1;
        }
        Ok(Before::Pass)
    }
}

/// A conversation over `fs`, its model resolved by `models`, Write calls
/// counted by `writes`, resuming as `resume` says.
async fn built(
    fs: &Arc<MemFs>,
    models: impl Fn(&str) -> Result<ResolvedModel, ModelError> + Send + Sync + 'static,
    writes: &Writes,
    resume: Resume,
) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(durable(), World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(models)
        .with_mod(writes.clone());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_durable_turn_stopped_after_a_side_effect_goes_on_without_running_it_again() {
    let fs = Arc::new(MemFs::new());
    let writes = Writes::default();
    let write = json!({"file_path": "/w/out.txt", "content": "effect"});
    let first = Hangs {
        script: ScriptedProvider::new([tool_answer(&[("call-1", "Write", write)])]),
        hang_at: 1,
        calls: Arc::default(),
        hung: Arc::default(),
    };
    let mut rt = built(&fs, first.resolver(), &writes, Resume::New).await;
    let id = rt.session_id();

    // The Write runs, its result lands, and the process stops while the
    // model is asked for the next step: the turn never ends.
    let mut sink = |_: LoopEvent| {};
    tokio::select! {
        end = rt.human_turn("write it", &mut sink) => panic!("the turn ended: {end:?}"),
        () = first.hung.notified() => {}
    }
    rt.hooks().flush().await;
    drop(rt);
    assert_eq!(writes.count(), 1);
    assert_eq!(
        fs.read_to_string(Path::new("/w/out.txt")).await.unwrap(),
        "effect"
    );

    let second = ScriptedProvider::new([text_answer("written")]);
    let mut rt = built(&fs, second.resolver(), &writes, Resume::Id(id.clone())).await;
    let key = rt.unfinished_turn().cloned().expect("the stopped turn");
    assert_eq!(key.as_str(), format!("{id}/1"));
    let input = rt
        .next_agent_turn()
        .expect("the stopped turn goes on first");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
    assert_eq!(writes.count(), 1, "the Write that ran does not run again");
    let asked = second.requests();
    assert_eq!(
        asked.len(),
        1,
        "one model call: the step the turn never took"
    );
    let last = asked[0].messages.last().expect("the Write's result");
    assert!(format!("{last:?}").contains("call-1"), "{last:?}");
    assert_eq!(rt.unfinished_turn(), None);
    assert_eq!(rt.next_agent_turn(), None, "nothing more to go on with");
    rt.hooks().flush().await;
    drop(rt);

    // Ended: a resume has no turn to go on with, and asks the model nothing.
    let third = ScriptedProvider::new([]);
    let rt = built(&fs, third.resolver(), &writes, Resume::Id(id)).await;
    assert_eq!(rt.unfinished_turn(), None, "an ended turn is not run again");
    assert!(third.requests().is_empty());
}

#[tokio::test]
async fn turns_keep_their_keys_and_a_plain_turn_follows_a_resumed_one() {
    let fs = Arc::new(MemFs::new());
    let writes = Writes::default();
    let first = Hangs {
        script: ScriptedProvider::new([text_answer("one")]),
        hang_at: 1,
        calls: Arc::default(),
        hung: Arc::default(),
    };
    let mut rt = built(&fs, first.resolver(), &writes, Resume::New).await;
    let id = rt.session_id();
    let end = rt.human_turn("first", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let mut sink = |_: LoopEvent| {};
    tokio::select! {
        end = rt.human_turn("second", &mut sink) => panic!("the turn ended: {end:?}"),
        () = first.hung.notified() => {}
    }
    rt.hooks().flush().await;
    drop(rt);

    let second = ScriptedProvider::new([text_answer("two"), text_answer("three")]);
    let mut rt = built(&fs, second.resolver(), &writes, Resume::Id(id.clone())).await;
    let key = rt
        .unfinished_turn()
        .cloned()
        .expect("the second turn stopped");
    assert_eq!(key.as_str(), format!("{id}/2"));
    // The human types before the stopped turn went on: it goes on first,
    // then the new prompt is a turn of its own.
    let end = rt.human_turn("third", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let asked = second.requests();
    assert_eq!(asked.len(), 2, "{asked:?}");
    let said = |i: usize| format!("{:?}", asked[i].messages.last().unwrap());
    assert!(said(0).contains("second"), "{}", said(0));
    assert!(said(1).contains("third"), "{}", said(1));
    rt.hooks().flush().await;
    let text = fs
        .read_to_string(&Path::new("/data/sessions").join(format!("{id}.jsonl")))
        .await
        .unwrap();
    let keys: Vec<_> = text
        .lines()
        .filter(|l| l.contains("\"type\":\"run\""))
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["key"].clone())
        .collect();
    assert_eq!(
        keys,
        [
            json!(format!("{id}/1")),
            json!(format!("{id}/2")),
            json!(format!("{id}/3"))
        ]
    );
}

#[tokio::test]
async fn with_durable_off_a_turn_writes_no_run_records() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([text_answer("hi")]);
    let settings = Settings {
        durable: false,
        ..durable()
    };
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    let id = rt.session_id();
    let end = rt.human_turn("hello", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    assert_eq!(rt.unfinished_turn(), None);
    rt.hooks().flush().await;
    let text = fs
        .read_to_string(&Path::new("/data/sessions").join(format!("{id}.jsonl")))
        .await
        .unwrap();
    assert!(!text.contains("\"type\":\"run\""), "{text}");
    assert!(!text.contains("\"type\":\"turn\""), "{text}");
}

mod agents;
mod code;
mod jobs;
mod resume_input;
mod resumes;
mod stops;
mod unknown_end;
