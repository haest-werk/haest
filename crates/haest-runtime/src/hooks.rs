//! The runtime's hooks ([`RuntimeHooks`]): the one object the loop, the
//! ledger and the task board report to. It persists every record to the
//! session file, tells the human through the [`Ui`], answers the per-model
//! questions from the catalog, and compacts the conversation before a model
//! call that would overflow (compact.rs). Before each of main's model calls
//! it also keeps the model's history file (history.rs) and, after a step
//! that ran tools, tells the model the meter (meter.rs).

mod compact;
mod history;
mod meter;
mod numbering;
mod overrides;

use std::{
    collections::HashSet,
    fmt,
    sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool},
    time::Instant,
};

use async_trait::async_trait;
use haest_core::{
    Agent, AgentHooks, Effort,
    caps::{TurnCaps, TurnCapsSource},
    catalog::{CacheFacts, InputModality, ModelFacts, ModelInfo, ModelPricing, Reasoning},
    compaction::{CompactionResult, needs_compaction},
    error::BoxError,
    fs::FsRef,
    ledger::{LedgerHooks, LedgerSnapshot},
    messages::{MediaPart, Message},
    now_ms,
    remedy::Remedies,
    session::{JsonlSessionFile, SessionRecord, SessionSink},
    tool::ToolServices,
};
use haest_providers::{Catalog, CatalogFacts};
use haest_settings::Settings;
use tokio_util::sync::CancellationToken;

pub(crate) use self::compact::Compact;
pub(crate) use self::overrides::{CompactOverrides, OverriddenCache};
use self::{compact::compaction_failed, history::HistoryFile, meter::Meter, numbering::Numbering};
use crate::Ui;

/// The runtime's hooks: what the agent loop, the ledger, the task list and
/// the tools report to.
///
/// It is the loop's [`AgentHooks`]: every message goes to the session file,
/// a tool with side effects runs only once the answer that called it is
/// written there, and a model call that would overflow the window is
/// compacted first. It is
/// the ledger's [`LedgerHooks`] (the spend goes to the session file) and the
/// tools' [`ToolServices`] (their log lines reach [`Ui::debug`] with `debug` on).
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
    /// The session file records go to now; /clear swaps it.
    store: Mutex<Arc<JsonlSessionFile>>,
    /// The model the system prompt names and a subagent starts on; kept in step
    /// with the agent's spec.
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

/// `ui`'s [`remedy`](Ui::remedy) for every limit: what the hooks hand on,
/// and the provider registry before the hooks exist.
pub(crate) fn remedies_of(ui: Arc<dyn Ui>) -> Remedies {
    Remedies::new(move |limit| ui.remedy(limit))
}

impl RuntimeHooks {
    /// Hooks on `settings` that tell the human through `ui` and write to the
    /// session file `store`, starting on the settings' model and effort, and
    /// answering what a model is from `facts`. With `history_file` on, main's
    /// history file is in `store`'s spill dir, read and written through `fs`;
    /// with `meter` on, the meter's time counts from now.
    ///
    /// Create `store`'s file first ([`JsonlSessionFile::create`] writes its
    /// header): a record appended before that lands in a file with no header,
    /// or nowhere. [`build`](fn@crate::build) sees to that. Needs a tokio
    /// runtime, as the session file does.
    pub(crate) fn new(
        settings: Settings,
        ui: Arc<dyn Ui>,
        store: JsonlSessionFile,
        facts: CatalogFacts,
        fs: FsRef,
    ) -> Self {
        let (model_spec, effort) = (settings.model_spec.clone(), settings.effort);
        let spill = settings.spill_dir(store.session_id());
        let history = (settings.history_file).then(|| HistoryFile::new(&spill, fs));
        let meter = settings.meter.then(|| Meter::new(Instant::now()));
        Self(Arc::new(Shared {
            settings,
            ui,
            store: Mutex::new(Arc::new(store)),
            model_spec: Mutex::new(model_spec),
            effort: Mutex::new(effort),
            effort_notes: Mutex::default(),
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

    /// The UI's [`remedy`](Ui::remedy) for every limit, as the loop, the
    /// ledger, the inbox's gate and the sandbox take it.
    pub(crate) fn remedies(&self) -> Remedies {
        remedies_of(self.0.ui.clone())
    }

    /// The session file records go to now. [`Runtime::clear`](crate::Runtime::clear)
    /// swaps it, so ask again rather than keep it.
    pub(crate) fn store(&self) -> Arc<JsonlSessionFile> {
        held(&self.0.store).clone()
    }

    /// A fresh session file (/clear); records go there from now on, its
    /// messages numbered from 1.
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
    /// and a subagent starts on.
    pub fn model_spec(&self) -> String {
        held(&self.0.model_spec).clone()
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

    /// The window of the model `spec`, in tokens: the `context_window`
    /// setting, else the built-in catalog's, else 200K.
    pub(crate) fn window(&self, spec: &str) -> u64 {
        let catalog = Catalog::builtin().model(spec);
        self.0.settings.window(catalog.map(|m| m.context_window))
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

impl ToolServices for RuntimeHooks {
    fn debug(&self, message: &str) {
        if self.0.settings.debug {
            self.0.ui.debug(message);
        }
    }
}

#[async_trait]
impl AgentHooks for RuntimeHooks {
    /// Main's message goes to the session file, numbered there; the number
    /// waits for the message's event, which names it by that number
    /// ([`EventSink::emit_numbered`](haest_core::EventSink::emit_numbered)).
    /// An answer counts on the meter.
    fn on_message(&self, msg: &Message) {
        if let (Some(meter), Message::Assistant(answer)) = (&self.0.meter, msg) {
            meter.answered(&answer.usage);
        }
        self.write_message(now_ms(), msg.clone(), true);
    }

    /// The runtime's own compaction, the human's /compact and a mod's alike.
    fn on_compaction(&self, result: &CompactionResult) {
        self.saved(result);
    }

    /// In this order, as Freehand has it: main takes the model's edit of
    /// its history file (`history_file`); a full window is summarised; after
    /// a step that ran tools main's model is told what became of an edit
    /// and the meter (`meter`); main's history goes into the file, so it
    /// holds what this call sends. A summary that fails ends the turn: tried
    /// again before every call it would cost two summary calls a step.
    async fn before_model_call(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        // A subagent has no history file and no meter.
        let main = agent.deps().subagent().is_none();
        let edited = main && self.adopt_edit(agent).await;
        // The last answer measured the history before the edit: the check
        // waits for the next answer, or it would summarise what the model
        // just cut down itself.
        if !edited && needs_compaction(agent.history(), &self.compaction_for(agent.model_spec())) {
            let done = self.compact_now(agent, cancel, Compact::Auto).await;
            done.map_err(|e| compaction_failed(&e))?;
        }
        if main {
            self.step_note(agent, Instant::now());
            self.write_history(agent).await;
        }
        Ok(())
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

/// The token caps follow the model's window.
impl TurnCapsSource for RuntimeHooks {
    fn turn_caps(&self, spec: &str) -> Option<TurnCaps> {
        Some(self.0.settings.turn_caps_for(self.window(spec)))
    }
}

/// The facts are the built-in catalog's rows.
/// The catalog's answers, with providers.json's prices and cache facts over
/// them ([`CatalogFacts`]).
#[warn(clippy::missing_trait_methods)]
impl ModelFacts for RuntimeHooks {
    fn model_info(&self, spec: &str) -> Option<ModelInfo> {
        self.0.facts.model_info(spec)
    }

    fn input_modalities(&self, spec: &str) -> Option<HashSet<InputModality>> {
        self.0.facts.input_modalities(spec)
    }

    fn reasoning(&self, spec: &str) -> Option<Reasoning> {
        self.0.facts.reasoning(spec)
    }

    fn pricing(&self, spec: &str) -> Option<ModelPricing> {
        self.0.facts.pricing(spec)
    }

    fn cache_facts(&self, spec: &str) -> Option<CacheFacts> {
        self.0.facts.cache_facts(spec)
    }
}

impl LedgerHooks for RuntimeHooks {
    fn persist(&self, snapshot: &LedgerSnapshot) {
        self.append(&SessionRecord::Ledger {
            t: now_ms(),
            ledger: snapshot.clone(),
        });
    }

    fn warn(&self, text: &str) {
        RuntimeHooks::warn(self, text);
    }
}
