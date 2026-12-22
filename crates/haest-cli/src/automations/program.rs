//! What the supervisor's rules run in: the human's machine and home, with no
//! conversation around.

use std::{io, sync::Arc};

use haest::automations::{
    Answer, Command, Entry, Lines, News, Notice, Over, Program, Saved, StepEnd, StepRun, Store,
    Watch, run_process, run_watch,
};
use serde_json::{Map, json};

use super::{
    notify::{say, show},
    rules::Places,
};

/// The supervisor's [`Program`].
pub(super) struct Permanent {
    pub at: Arc<Places>,
    /// None when a rule is only tried out: nothing is kept of it.
    store: Option<Store>,
    #[cfg(feature = "daemon")]
    pub sessions: super::session::Sessions,
}

impl Permanent {
    pub(super) fn new(at: Arc<Places>, store: Option<Store>) -> Self {
        #[cfg(feature = "daemon")]
        let sessions = super::session::Sessions::new(at.clone());
        Self {
            at,
            store,
            #[cfg(feature = "daemon")]
            sessions,
        }
    }

    /// Something could not be kept: the rule goes on, the log says so.
    fn keep(&self, rule: &str, keep: impl FnOnce(&Store) -> io::Result<()>) {
        if let Some(Err(error)) = self.store.as_ref().map(keep) {
            say(&format!("{rule}: what it did is not kept: {error}"));
        }
    }
}

impl Program for Permanent {
    async fn step(&self, step: StepRun) -> StepEnd {
        match step.kind.as_str() {
            "notify" => {
                let text = match &step.with["text"] {
                    serde_json::Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                let shown = show(&step.rule, &text).await;
                StepEnd::ok(Map::from_iter([("shown".into(), json!(shown))]))
            }
            #[cfg(feature = "daemon")]
            super::session::KIND => self.sessions.step(step).await,
            other => StepEnd::failed(format!("there is no `{other}` step here"), Map::new()),
        }
    }

    async fn run(&self, mut command: Command, lines: Option<Lines>) -> io::Result<Answer> {
        let mut env = self.at.env.clone();
        env.append(&mut command.env);
        (command.env, command.env_clear) = (env, true);
        run_process(command, lines).await
    }

    async fn watch(&self, watch: Watch, news: News) -> io::Result<()> {
        run_watch(watch.within(&self.at.home), news).await
    }

    fn save(&self, saved: &Saved) {
        self.keep(saved.name(), |store| store.save(saved));
    }

    fn record(&self, entry: &Entry) {
        self.keep(&entry.rule, |store| store.record(entry));
    }

    fn over(&self, rule: &str, why: Over) {
        say(&format!(
            "{rule} is over: {}",
            match why {
                Over::StopAfter => "its `stop-after` came",
                _ => "nothing can wake it any more",
            }
        ));
        self.keep(rule, |store| {
            self.at.end(rule)?;
            store.remove(rule)
        });
    }

    fn tell(&self, rule: &str, notice: &Notice) {
        let (title, text) = (rule.to_string(), notice.to_string());
        tokio::spawn(async move { show(&title, &text).await });
    }
}
