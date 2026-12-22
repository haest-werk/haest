//! What haest gives the rules' runner ([`Glue`]): the shell, the inbox, the
//! background jobs, the session file and the human's ear.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

use haest_automations::{
    Answer, Command, Lines, News, Notice, Over, Program, Saved, StepEnd, StepRun, Watch,
    WeakRunner, Work, run_watch,
};
use haest_core::{
    WorkspaceMode, WorkspaceRef, deps::ClockRef, ledger::Ledger, run::RunStoreRef,
    workspace::ExecOptions,
};
use haest_mods::PlanMod;
use haest_tools::{Job, JobHub, JobStatus};
use serde_json::{Map, Value};
use tokio::sync::watch;

use super::{
    PROMPT,
    jobs::{Followers, Splitter, hear},
    record::Records,
    shell, text,
};
use crate::{RuntimeHooks, Ui, inbox::InboxSender, refused::RefusedTools};

/// The runner stops a command that takes too long; this only has to be
/// longer than a step may take.
const LONGEST: Duration = Duration::from_secs(8 * 24 * 60 * 60);

/// How often a step that plan mode holds looks whether it is off.
const PLAN_LOOK: Duration = Duration::from_millis(500);

/// What a rule's prompts cost, on the day (local) they were read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Spent {
    day: Option<chrono::NaiveDate>,
    usd: f64,
}

/// What of the conversation the rules reach.
pub(crate) struct Parts {
    pub(crate) hooks: RuntimeHooks,
    pub(crate) workspace: WorkspaceRef,
    pub(crate) clock: ClockRef,
    pub(crate) inbox: InboxSender,
    pub(crate) ledger: Ledger,
    pub(crate) plan: PlanMod,
    /// Whether the conversation has a Bash at all, and which tools the human
    /// switched off since.
    pub(crate) bash: bool,
    pub(crate) refused: RefusedTools,
    /// The background jobs, and who follows them.
    pub(crate) jobs: Option<(JobHub, Followers)>,
    /// The session file, with durable turns on.
    pub(crate) records: Option<RunStoreRef>,
}

/// The conversation, as the rules' runner reaches it.
pub(crate) struct Glue {
    parts: Parts,
    records: Option<Records>,
    runner: OnceLock<WeakRunner<Self>>,
    /// While a turn of main's runs: what the conversation had cost when it
    /// began.
    turn: watch::Sender<Option<f64>>,
    /// Something about a rule is another than it was.
    changed: watch::Sender<()>,
    spent: Mutex<HashMap<String, Spent>>,
}

impl Glue {
    pub(crate) fn new(parts: Parts) -> Self {
        Self {
            records: parts.records.clone().map(Records),
            parts,
            runner: OnceLock::new(),
            turn: watch::Sender::default(),
            changed: watch::Sender::default(),
            spent: Mutex::default(),
        }
    }

    /// The runner it is the program of.
    pub(super) fn know(&self, runner: WeakRunner<Self>) {
        let _ = self.runner.set(runner);
    }

    /// Whether the conversation works on this machine, not in a sandbox.
    pub(super) fn on_the_machine(&self) -> bool {
        self.parts.hooks.settings().workspace == WorkspaceMode::Real
    }

    /// `watch` with its paths taken from where the conversation works.
    pub(super) fn here(&self, watch: Watch) -> Watch {
        watch.within(&self.parts.hooks.settings().cwd)
    }

    pub(super) fn has_jobs(&self) -> bool {
        self.parts.jobs.is_some()
    }

    #[cfg(feature = "durable")]
    pub(super) fn hooks(&self) -> &RuntimeHooks {
        &self.parts.hooks
    }

    pub(super) fn ui(&self) -> Arc<dyn Ui> {
        self.parts.hooks.ui().clone()
    }

    pub(super) fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// Whether a restart brings the rules back.
    pub(super) fn durable(&self) -> bool {
        self.records.is_some()
    }

    /// Whether the rules may run commands now: as long as the model may.
    pub(super) fn may_run(&self) -> Result<(), &'static str> {
        let off = self.parts.refused.names().iter().any(|name| name == "Bash");
        if self.parts.bash && !off {
            return Ok(());
        }
        Err(
            "this conversation has no Bash, so a rule in it runs no command: no `run`, `poll` or `command`",
        )
    }

    /// The rule `name` was taken away, and what it sent main with it.
    pub(super) fn taken_away(&self, name: &str) {
        self.parts.inbox.take_back(name);
        self.removed(name);
    }

    /// The rule `name` is there no more.
    fn removed(&self, name: &str) {
        if let Some(records) = &self.records {
            records.ended(name);
        }
        self.changed.send_replace(());
    }

    pub(super) fn turn_began(&self) {
        self.turn.send_replace(Some(self.parts.ledger.usd()));
    }

    pub(super) fn turn_over(&self) {
        let now = self.parts.ledger.usd();
        let before = self.turn.send_replace(None).unwrap_or(now);
        self.parts.inbox.turn_over((now - before).max(0.0));
    }

    /// What the prompts of `rule` cost today, with `more` added.
    fn spend(&self, rule: &str, more: f64) -> f64 {
        let now = i64::try_from(self.now()).unwrap_or(i64::MAX);
        let day = chrono::DateTime::from_timestamp_millis(now)
            .map(|at| at.with_timezone(&chrono::Local).date_naive());
        let mut all = self.spent.lock().unwrap_or_else(PoisonError::into_inner);
        let spent = all.entry(rule.to_string()).or_default();
        if spent.day != day {
            *spent = Spent { day, usd: 0.0 };
        }
        spent.usd += more;
        spent.usd
    }

    /// Wake main with the step's prompt and wait until a turn that read it is
    /// over: what fires meanwhile is made one, and waits its turn (E33). A
    /// run that is stopped before then takes its prompt back.
    async fn prompt(&self, step: &StepRun) -> Result<(), String> {
        let most = most_usd(&step.with)?;
        let gone = || "no turn of the conversation read it".to_string();
        if let Some(why) = self.parts.ledger.exhausted() {
            return Err(why);
        }
        if let Some(most) = most.filter(|most| self.spend(&step.rule, 0.0) >= *most) {
            return Err(format!(
                "its prompts cost ${most} today, as much as `max-daily-usd` lets them"
            ));
        }
        let runner = self.runner.get().and_then(WeakRunner::upgrade);
        let rules = runner.map_or_else(Vec::new, |runner| runner.rules());
        let about = (rules.iter()).find(|rule| rule.name() == step.rule);
        let about = about.and_then(|rule| rule.description());
        let letter = self
            .parts
            .inbox
            .follow(&step.rule, text::fired(step, about));
        let cost = letter.read().await.ok_or_else(gone)?;
        self.spend(&step.rule, cost);
        Ok(())
    }
}

/// `max-daily-usd`, when the step has one.
fn most_usd(with: &Map<String, Value>) -> Result<Option<f64>, String> {
    let Some(most) = with.get("max-daily-usd") else {
        return Ok(None);
    };
    let read = match most {
        Value::String(text) => text.trim_start_matches('$').parse().ok(),
        other => other.as_f64(),
    };
    match read.filter(|usd: &f64| usd.is_finite() && *usd > 0.0) {
        Some(usd) => Ok(Some(usd)),
        None => Err(format!("`max-daily-usd` is an amount above 0, not {most}")),
    }
}

/// How a job that ended did.
fn end_of(job: &Job) -> io::Result<i32> {
    match (job.status, job.exit_code) {
        (JobStatus::Exited, Some(code)) => Ok(code),
        _ => Err(io::Error::other(format!("job {} {}", job.id, job.state()))),
    }
}

impl Program for Glue {
    async fn step(&self, step: StepRun) -> StepEnd {
        let did = match step.kind.as_str() {
            PROMPT => self.prompt(&step).await,
            _ => {
                let text = text::plain(&step.with["text"]);
                self.parts.hooks.info(&format!("[{}] {text}", step.rule));
                Ok(())
            }
        };
        match did {
            Ok(()) => StepEnd::ok(Map::new()),
            Err(why) => StepEnd::failed(why, Map::new()),
        }
    }

    /// Through the workspace, as Bash runs a command: its sandbox, its
    /// environment and its shell.
    async fn run(&self, command: Command, lines: Option<Lines>) -> io::Result<Answer> {
        self.may_run().map_err(io::Error::other)?;
        let opts = ExecOptions::new(self.parts.hooks.settings().cwd.clone(), LONGEST);
        let _stops_with_this = opts.cancel.clone().drop_guard();
        let (shell, line) = (&self.parts.workspace, shell::line(&command));
        let Some(lines) = lines else {
            let did = shell.shell(&line, opts).await;
            return Ok(Answer::new(did.exit_code, did.stdout, did.stderr));
        };
        let split = Arc::new(Mutex::new(Splitter::default()));
        let (into, to) = (split.clone(), lines.clone());
        let hear = move |chunk: &str| {
            let mut split = into.lock().unwrap_or_else(PoisonError::into_inner);
            split.push(chunk, |line| to.line(line));
        };
        let did = shell.shell_streaming(&line, opts, hear.into()).await;
        let mut split = split.lock().unwrap_or_else(PoisonError::into_inner);
        split.finish(|line| lines.line(line));
        Ok(Answer::new(did.exit_code, "", ""))
    }

    async fn follow(&self, id: String, lines: Lines) -> io::Result<i32> {
        let none = || io::Error::other(format!("there is no job {id}"));
        let (jobs, followers) = self.parts.jobs.as_ref().ok_or_else(none)?;
        let news = followers.follow(&id);
        let running = (jobs.get(&id)).is_some_and(|job| job.status == JobStatus::Running);
        hear(news, running, |line| lines.line(line)).await;
        end_of(&jobs.get(&id).ok_or_else(none)?)
    }

    async fn watch(&self, watch: Watch, news: News) -> io::Result<()> {
        run_watch(self.here(watch), news).await
    }

    /// A prompt waits for the turn that runs to end (E32); a command until
    /// plan mode, which changes nothing, is off (E30).
    async fn ready(&self, work: &Work) {
        match work {
            Work::Uses { kind, .. } if kind == PROMPT => {
                let _ = self.turn.subscribe().wait_for(Option::is_none).await;
            }
            Work::Run { .. } => {
                while self.parts.plan.is_on() {
                    tokio::time::sleep(PLAN_LOOK).await;
                }
            }
            _ => {}
        }
    }

    fn now(&self) -> u64 {
        self.parts.clock.now_ms()
    }

    fn save(&self, saved: &Saved) {
        if let Some(records) = &self.records {
            records.kept(saved);
        }
        self.changed.send_replace(());
    }

    fn over(&self, rule: &str, why: Over) {
        let why = match why {
            Over::StopAfter => "its time is up",
            Over::NothingLeft => "nothing can wake it any more",
            _ => "it is over",
        };
        self.parts
            .hooks
            .info(&format!("Automation {rule} ended: {why}."));
        self.removed(rule);
    }

    fn tell(&self, rule: &str, notice: &Notice) {
        let notice = text::notice(rule, notice);
        self.parts.hooks.warn(&notice);
    }
}
