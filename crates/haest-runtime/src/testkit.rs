//! For tests: bare settings in `/w`, and a host whose [`Ui`] keeps every warning.

use std::{
    path::Path,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use haest_core::{compaction::CompactionResult, fs::MemFs, session::JsonlSessionFile};
use haest_mods::{ApprovalAnswer, ApprovalRequest, Prompter};
use haest_providers::CatalogFacts;
use haest_settings::Settings;

use crate::{RuntimeHooks, Ui};

pub(crate) fn settings() -> Settings {
    Settings::bare("/w", "/h")
}

/// Keeps what the runtime warned about, what it told the human, each
/// compaction it reported (manual, context before), and each time it said
/// a compaction runs (true) or ended (false).
#[derive(Default)]
pub(crate) struct Recorded(
    Mutex<Vec<String>>,
    Mutex<Vec<String>>,
    Mutex<Vec<(bool, u64)>>,
    Mutex<Vec<bool>>,
);

impl Recorded {
    pub(crate) fn warnings(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    pub(crate) fn compactions(&self) -> Vec<(bool, u64)> {
        self.2.lock().unwrap().clone()
    }

    pub(crate) fn infos(&self) -> Vec<String> {
        self.1.lock().unwrap().clone()
    }

    pub(crate) fn compacting(&self) -> Vec<bool> {
        self.3.lock().unwrap().clone()
    }
}

impl Ui for Recorded {
    fn info(&self, text: &str) {
        self.1.lock().unwrap().push(text.into());
    }
    fn warn(&self, text: &str) {
        self.0.lock().unwrap().push(text.into());
    }
    fn error(&self, text: &str) {
        self.warn(text);
    }
    fn compacted(&self, result: &CompactionResult, manual: bool) {
        self.2.lock().unwrap().push((manual, result.context_before));
    }
    fn compacting(&self, on: bool) {
        self.3.lock().unwrap().push(on);
    }
}

/// A host on these settings; its session file is in memory. Needs a tokio runtime.
pub(crate) fn hooks(settings: Settings) -> (RuntimeHooks, Arc<Recorded>) {
    hooks_on(settings, MemFs::new())
}

/// [`hooks`] whose world's files (the history file's) are `fs`.
pub(crate) fn hooks_on(
    settings: Settings,
    fs: impl Into<haest_core::fs::FsRef>,
) -> (RuntimeHooks, Arc<Recorded>) {
    let ui = Arc::new(Recorded::default());
    let store = JsonlSessionFile::new(MemFs::new(), Path::new("/d"), "t").unwrap();
    let hooks = RuntimeHooks::new(
        settings,
        ui.clone(),
        haest_core::remedy::Remedies::default(),
        store,
        CatalogFacts::default(),
        fs.into(),
    );
    (hooks, ui)
}

/// Says no to every ask.
pub(crate) struct Deny;

#[async_trait]
impl Prompter for Deny {
    async fn prompt(&self, _: &ApprovalRequest) -> ApprovalAnswer {
        ApprovalAnswer::Deny
    }
}
