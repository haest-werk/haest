//! The runtime's hooks ([`RuntimeHooks`]): the one object the loop, the
//! ledger and the task board report to. It persists every record to the
//! session file, tells the human through the [`Ui`], answers the per-model
//! questions from the catalog (services.rs), and compacts the conversation
//! before a model call that would overflow (compact.rs). Before each of
//! main's model calls it also keeps the model's history file (history.rs)
//! and tells the model the meter (meter.rs), in the order before_call.rs
//! gives.

mod before_call;
mod compact;
mod history;
mod meter;
mod numbering;
mod overrides;
mod services;
mod turn_caps;
mod wakers;

use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool},
};

use async_trait::async_trait;
use haest_core::{
    Agent, AgentHooks, Effort,
    compaction::CompactionResult,
    error::BoxError,
    fs::FsRef,
    messages::{MediaPart, Message},
    now_ms,
    remedy::Remedies,
    session::{JsonlSessionFile, SessionRecord, SessionSink},
};
use haest_providers::CatalogFacts;
use haest_settings::Settings;
use tokio_util::sync::CancellationToken;

pub(crate) use self::before_call::MainHooks;
pub(crate) use self::compact::Compact;
pub(crate) use self::overrides::{CompactOverrides, OverriddenCache};
pub(crate) use self::turn_caps::TurnCapOverrides;
#[cfg(feature = "session")]
pub(crate) use self::wakers::due;
pub(crate) use self::wakers::{Wakers, begin_turn};
use self::{history::HistoryFile, meter::Meter, numbering::Numbering};
use crate::Ui;

/// The runtime's hooks: what the agent loop, the ledger, the task list and
/// the tools report to.
///
/// It is the loop's [`AgentHooks`]: every message goes to the session file,
/// a tool with side effects runs only once the answer that called it is
/// written there, and a model call that would overflow the window is
/// compacted first. It is
/// the ledger's [`LedgerHooks`](haest_core::ledger::LedgerHooks) (the spend
/// goes to the session file) and the tools'
/// [`ToolServices`](haest_core::tool::ToolServices) (their log lines reach
/// [`Ui::debug`] with `debug` on).
/// It answers the per-model questions (window, caps, input kinds, effort
/// levels) from the settings and the built-in catalog, and keeps the model and
/// effort the conversation is on now, which a subagent starts on.
///
/// [`build`](fn@crate::build) makes one, read on the runtime as
/// [`Runtime::hooks`](crate::Runtime::hooks). A cheap `Clone`: every clone is
/// the same hooks, so a host that hands the runtime to a session keeps one to
/// tell the human through, or to flush the session file at exit.
#[derive(Clone)]
pub struct RuntimeHooks(Arc<Shared>);

/// What every clone of a [`RuntimeHooks`] shares.
struct Shared {
    /// The run's settings, as handed in.
    settings: Settings,
    /// The host's UI.
    ui: Arc<dyn Ui>,
    /// The host's way past each limit ([`RuntimeInputs::with_remedies`](crate::RuntimeInputs::with_remedies)).
    remedies: Remedies,
    /// The session file records go to now; /clear swaps it.
    store: Mutex<Arc<JsonlSessionFile>>,
    /// The model the system prompt names and, unless `subagent_model` names
    /// one, a subagent starts on; kept in step with the agent's spec.
    model_spec: Mutex<String>,
    /// The effort a subagent starts on; kept in step with the agent's.
    effort: Mutex<Option<Effort>>,
    /// The models the human was told once that they do not take an effort.
    effort_notes: Mutex<HashSet<String>>,
    /// What each model is: the built-in catalog with providers.json over it.
    facts: CatalogFacts,
    /// The human's /compact is running ([`Compact::Manual`]): the compaction
    /// it makes is theirs, every other one is haest's own.
    manual_compaction: AtomicBool,
    /// What a peer changed about compaction while it runs.
    compact_overrides: Arc<CompactOverrides>,
    /// The caps on each turn the human changed (`/budget`).
    turn_caps: Mutex<turn_caps::HumanTurnCaps>,
    /// The numbers of the session file's messages.
    numbering: Mutex<Numbering>,
    /// Main's history file, with `history_file` on.
    history: Option<HistoryFile>,
    /// What the meter counts, with `meter` on.
    meter: Option<Meter>,
}

/// Every lock here is held only while this file's own code runs (never the
/// UI, never a write), so a poisoned one is a bug here.
fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().expect("a runtime hooks lock poisoned")
}

impl RuntimeHooks {
    /// Hooks on `settings` that tell the human through `ui`, with the
    /// host's `remedies`, and write to the session file `store`, starting
    /// on the settings' model and effort, and answering what a model is
    /// from `facts`. With `history_file` on, main's history file is in
    /// `store`'s spill dir, read and written through `fs`; with `meter` on,
    /// the meter's time counts from now.
    ///
    /// Create `store`'s file first ([`JsonlSessionFile::create`] writes its
    /// header): a record appended before that lands in a file with no header,
    /// or nowhere. [`build`](fn@crate::build) sees to that. Needs a tokio
    /// runtime, as the session file does.
    pub(crate) fn new(
        settings: Settings,
        ui: Arc<dyn Ui>,
        remedies: Remedies,
        store: JsonlSessionFile,
        facts: CatalogFacts,
        fs: FsRef,
    ) -> Self {
        let (model_spec, effort) = (settings.model_spec.clone(), settings.effort);
        let spill = settings.spill_dir(store.session_id());
        let history = (settings.history_file).then(|| HistoryFile::new(&spill, fs));
        let meter = settings.meter.then(|| Meter::new(now_ms()));
        Self(Arc::new(Shared {
            settings,
            ui,
            remedies,
            store: Mutex::new(Arc::new(store)),
            model_spec: Mutex::new(model_spec),
            effort: Mutex::new(effort),
            effort_notes: Mutex::default(),
            turn_caps: Mutex::default(),
            facts,
            manual_compaction: AtomicBool::new(false),
            compact_overrides: Arc::default(),
            numbering: Mutex::default(),
            history,
            meter,
        }))
    }

    /// What a peer changed about compaction while the conversation runs.
    pub(crate) fn compact_overrides(&self) -> &Arc<CompactOverrides> {
        &self.0.compact_overrides
    }

    /// The run's settings, as handed in. Their `model_spec` and `effort` are
    /// what the run started from: the ones in use now are
    /// [`model_spec`](Self::model_spec) and [`effort`](Self::effort).
    pub fn settings(&self) -> &Settings {
        &self.0.settings
    }

    /// The host's UI.
    pub(crate) fn ui(&self) -> &Arc<dyn Ui> {
        &self.0.ui
    }

    /// The host's way past each limit, as the loop, the ledger, the inbox's
    /// gate and the sandbox take it.
    pub(crate) fn remedies(&self) -> Remedies {
        self.0.remedies.clone()
    }

    /// The session file records go to now. [`Runtime::clear`](crate::Runtime::clear)
    /// swaps it, so ask again rather than keep it.
    pub(crate) fn store(&self) -> Arc<JsonlSessionFile> {
        held(&self.0.store).clone()
    }

    /// A fresh session file (/clear); records go there from now on, its
    /// messages numbered from 1. Its caller replaces the history too
    /// ([`history_replaced`](Self::history_replaced)).
    pub(crate) fn swap_store(&self, store: JsonlSessionFile) {
        *held(&self.0.store) = Arc::new(store);
        *held(&self.0.numbering) = Numbering::default();
    }

    /// Queue `record` for the session file. It returns at once: the write runs
    /// in order on the file's own task, and a failed one goes to
    /// [`Ui::error`]. A message is written under the file's next number
    /// (its `n`), whatever number it came with.
    pub fn append(&self, record: &SessionRecord) {
        match record {
            SessionRecord::Message { t, message, .. } => {
                self.write_message(*t, message.clone(), false);
            }
            _ => self.store().append(record),
        }
    }

    /// Wait until every record queued so far is written. A host awaits it
    /// after each turn and before it exits. A write that failed went to
    /// [`Ui::error`] already.
    pub async fn flush(&self) {
        let _ = self.store().flush().await;
    }

    /// The model spec the conversation is on now: what the system prompt names
    /// and, unless the `subagent_model` setting names one, a subagent starts on.
    pub fn model_spec(&self) -> String {
        held(&self.0.model_spec).clone()
    }

    /// The model a subagent starts on unless its call names one, and
    /// WebFetch's prompt model: the `subagent_model` setting's, else the
    /// conversation's current one ([`model_spec`](Self::model_spec)), so a
    /// `/model` switch or a resume's saved model reaches both.
    pub(crate) fn subagent_default_spec(&self) -> String {
        let set = self.settings().subagent_model_spec.clone();
        set.unwrap_or_else(|| self.model_spec())
    }

    pub(crate) fn set_model_spec(&self, spec: &str) {
        *held(&self.0.model_spec) = spec.to_string();
    }

    /// The effort the conversation is on now (None = the model's default):
    /// what a subagent starts on.
    pub fn effort(&self) -> Option<Effort> {
        *held(&self.0.effort)
    }

    pub(crate) fn set_effort(&self, effort: Option<Effort>) {
        *held(&self.0.effort) = effort;
    }

    /// [`Ui::info`] on the host's UI.
    pub fn info(&self, text: &str) {
        self.0.ui.info(text);
    }

    /// [`Ui::warn`] on the host's UI.
    pub fn warn(&self, text: &str) {
        self.0.ui.warn(text);
    }

    /// [`Ui::error`] on the host's UI.
    pub fn error(&self, text: &str) {
        self.0.ui.error(text);
    }
}

/// The session file, the model and effort the conversation is on now.
impl fmt::Debug for RuntimeHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeHooks")
            .field("store", &self.store())
            .field("model_spec", &self.model_spec())
            .field("effort", &self.effort())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl AgentHooks for RuntimeHooks {
    /// Main's message goes to the session file, numbered there; the number
    /// waits for the message's event, which names it by that number
    /// ([`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)).
    /// An answer counts on the meter, and ends the wait on an edit of the
    /// history file (history/rejected.rs). Only main's reach here: a
    /// subagent's loop never asks the conversation's hooks.
    fn on_message(&self, msg: &Message) {
        if let Message::Assistant(answer) = msg {
            self.count_answer(&answer.usage);
            self.history_answered(answer);
        }
        self.write_message(now_ms(), msg.clone(), true);
    }

    /// The runtime's own compaction, the human's /compact and a mod's alike.
    fn on_compaction(&self, result: &CompactionResult) {
        self.saved(result);
    }

    /// The history file and the meter's steps, then a full window
    /// summarised (before_call.rs); the agent's hooks write the file after
    /// the mods.
    async fn before_model_call(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.before_call(agent, cancel).await
    }

    /// The answer that asked for the calls is written before any of them
    /// runs, so a resume after a crash knows they may have run.
    async fn before_effects(&self) {
        self.flush().await;
    }

    fn on_media_withheld(&self, parts: &[MediaPart], model: &str) {
        self.warn(&format!(
            "{} attachment(s) withheld: {model} cannot read them.",
            parts.len()
        ));
    }

    fn on_effort_fitted(&self, model: &str, used: Effort) {
        let key = format!("{model}:{}", used.as_str());
        if held(&self.0.effort_notes).insert(key) {
            self.info(&format!(
                "{model} does not take that effort; sent {}.",
                used.as_str()
            ));
        }
    }

    /// A turn's warning threshold: the human hears it as the ledger's.
    fn on_warning(&self, text: &str) {
        RuntimeHooks::warn(self, text);
    }
}
