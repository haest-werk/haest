//! What haest gives the rules' runner ([`Glue`]): the shell, the inbox, the
//! background jobs, the session file and the human's ear.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::Duration,
};

use haest_automations::{
    Answer, Command, Lines, Notice, Over, Program, Saved, StepEnd, StepRun, WeakRunner,
};
use haest_core::{
    WorkspaceRef, deps::ClockRef, ledger::Ledger, run::RunStoreRef, workspace::ExecOptions,
};
use haest_mods::PlanMod;
use haest_tools::{Inbox, Job, JobHub, JobStatus};
use serde_json::{Map, Value};
use tokio::sync::watch;

use super::{
    PROMPT,
    jobs::{Followers, Splitter, hear},
    record::Records,
    shell, text,
};
use crate::{RuntimeHooks, Ui, inbox::InboxSender};

/// The runner stops a command that takes too long; this only has to be
/// longer than a step may take.
const LONGEST: Duration = Duration::from_secs(8 * 24 * 60 * 60);

/// How often a step that plan mode holds looks whether it is off.
const PLAN_LOOK: Duration = Duration::from_millis(500);

/// Main's turns, as a `prompt` step waits for them.
#[derive(Debug, Clone, Copy, Default)]
struct Turns {
    running: bool,
    /// How many ended that took in what waited.
    over: u64,
    /// What the conversation had cost when the last one began, and what
    /// the last one did.
    before: f64,
    cost: f64,
}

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
    turns: watch::Sender<Turns>,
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
            turns: watch::Sender::default(),
            changed: watch::Sender::default(),
            spent: Mutex::default(),
        }
    }

    /// The runner it is the program of.
    pub(super) fn know(&self, runner: WeakRunner<Self>) {
        let _ = self.runner.set(runner);
    }

    pub(super) fn has_jobs(&self) -> bool {
        self.parts.jobs.is_some()
    }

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

    /// The rule `name` was taken away.
    pub(super) fn removed(&self, name: &str) {
        if let Some(records) = &self.records {
            records.ended(name);
        }
        self.changed.send_replace(());
    }

    pub(super) fn turn_began(&self) {
        let before = self.parts.ledger.usd();
        self.turns.send_modify(|turns| {
            turns.running = true;
            turns.before = before;
        });
    }

    pub(super) fn turn_over(&self, read: bool) {
        let now = self.parts.ledger.usd();
        self.turns.send_modify(|turns| {
            turns.running = false;
            if read {
                turns.over += 1;
                turns.cost = (now - turns.before).max(0.0);
            }
        });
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

    /// Wake main with the step's prompt, between two turns of its own, and
    /// wait until a turn has read it: what fires meanwhile is made one, and
    /// waits its turn (E32, E33).
    async fn prompt(&self, step: &StepRun) -> Result<(), String> {
        let most = most_usd(&step.with)?;
        let gone = |_| "the conversation ended".to_string();
        let mut turns = self.turns.subscribe();
        let over = {
            let between = turns.wait_for(|turns| !turns.running).await;
            between.map_err(gone)?.over
        };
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
        self.parts.inbox.submit(text::fired(step, about));
        let read = turns.wait_for(|turns| turns.over > over).await;
        let cost = read.map_err(gone)?.cost;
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
        // A step's: plan mode changes nothing until it is off (E30). A
        // poll or a watched command only looks.
        while command.input.is_some() && self.parts.plan.is_on() {
            tokio::time::sleep(PLAN_LOOK).await;
        }
        let mut opts = ExecOptions::new(self.parts.hooks.settings().cwd.clone(), LONGEST);
        if let Some(dir) = &command.script.working_directory {
            opts.cwd = opts.cwd.join(dir);
        }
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
