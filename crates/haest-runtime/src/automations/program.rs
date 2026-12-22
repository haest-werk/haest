//! What haest gives the rules' runner ([`Glue`]): the shell, the inbox, the
//! background jobs, the session file and the human's ear.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    time::{Duration, Instant},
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
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::watch;

use super::{
    AGENT, CODE, PROMPT, Part,
    jobs::{Followers, Splitter, hear},
    record::Records,
    shell,
    steps::{Reach, writes},
    text,
};
use crate::{RuntimeHooks, Ui, fetch_model::FetchModel, inbox::InboxSender, refused::RefusedTools};

/// The runner stops a command that takes too long; this only has to be
/// longer than a step may take.
const LONGEST: Duration = Duration::from_secs(8 * 24 * 60 * 60);

/// How often a step that plan mode holds looks whether it is off.
const PLAN_LOOK: Duration = Duration::from_millis(500);

/// While a turn of main's runs: what the conversation had cost when it
/// began, and when that was.
type Turn = Option<(f64, Instant)>;

/// The rules whose runs led to something, by its name.
pub(super) type Chains = HashMap<String, Vec<String>>;

/// What a rule's steps cost, on the day (local) they did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Spent {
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
    /// The one who answers a `judge` step.
    pub(crate) asks: FetchModel,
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
    pub(super) parts: Parts,
    pub(super) reach: OnceLock<Reach>,
    records: Option<Records>,
    pub(super) runner: OnceLock<WeakRunner<Self>>,
    turn: watch::Sender<Turn>,
    /// What led to the last prompt of each rule.
    prompts: Mutex<Chains>,
    /// What led to each agent a step waits for, by the name it asked for.
    pub(super) own_agents: Mutex<Chains>,
    /// What led to each program that runs, by the step's rule and run.
    pub(super) own_programs: Mutex<HashMap<(String, u64), Vec<String>>>,
    /// The subagents that run, by id: their name, and what led to them.
    agents: Mutex<HashMap<String, (String, Vec<String>)>>,
    /// Something about a rule is another than it was.
    changed: watch::Sender<()>,
    pub(super) spent: Mutex<HashMap<String, Spent>>,
}

impl Glue {
    pub(crate) fn new(parts: Parts) -> Self {
        Self {
            records: parts.records.clone().map(Records),
            parts,
            reach: OnceLock::new(),
            runner: OnceLock::new(),
            turn: watch::Sender::default(),
            prompts: Mutex::default(),
            own_agents: Mutex::default(),
            own_programs: Mutex::default(),
            agents: Mutex::default(),
            changed: watch::Sender::default(),
            spent: Mutex::default(),
        }
    }

    /// The runner it is the program of.
    pub(super) fn know(&self, runner: WeakRunner<Self>) {
        let _ = self.runner.set(runner);
    }

    /// `watch` with its paths taken from where the conversation works.
    pub(super) fn here(&self, watch: Watch) -> Watch {
        watch.within(&self.parts.hooks.settings().cwd)
    }

    /// What of haest its rules may use.
    pub(super) fn parts(&self) -> Vec<Part> {
        let settings = self.parts.hooks.settings();
        let has = [
            (Part::Jobs, self.parts.jobs.is_some()),
            (Part::Machine, settings.workspace == WorkspaceMode::Real),
            (Part::Agents, settings.agents),
            (Part::Code, settings.code),
        ];
        has.into_iter()
            .filter_map(|(part, there)| there.then_some(part))
            .collect()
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

    /// Whether the human or a mod took `tool` away.
    pub(super) fn is_off(&self, tool: &str) -> bool {
        let hides = |reach: &Reach| reach.tools.hides(tool);
        self.parts.refused.names().iter().any(|name| name == tool)
            || self.reach.get().is_some_and(hides)
    }

    /// Whether the rules may run commands now: as long as the model may.
    pub(super) fn may_run(&self) -> Result<(), &'static str> {
        if self.parts.bash && !self.is_off("Bash") {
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
        let now = (self.total_usd(), Instant::now());
        self.turn.send_replace(Some(now));
    }

    /// What the turn that runs cost so far, and how long it has gone on.
    pub(super) fn turn_so_far(&self) -> (f64, Duration) {
        let turn = *self.turn.borrow();
        turn.map_or_else(Default::default, |(before, began)| {
            ((self.total_usd() - before).max(0.0), began.elapsed())
        })
    }

    pub(super) fn turn_over(&self) {
        let (usd, _) = self.turn_so_far();
        self.turn.send_replace(None);
        self.parts.inbox.turn_over(usd);
    }

    pub(super) fn total_usd(&self) -> f64 {
        self.parts.ledger.usd()
    }

    /// The rules whose runs led to the turn that runs: those whose prompts
    /// it read, and theirs.
    pub(super) fn turns_chain(&self) -> Vec<String> {
        let prompts = locked(&self.prompts);
        let read = self.parts.inbox.reading();
        (read.iter())
            .filter_map(|rule| prompts.get(rule))
            .flatten()
            .cloned()
            .collect()
    }

    /// The subagent `id` started. What led to it is what led to the step
    /// that asked for its name, or to the agent that started it. Another one
    /// main has may be the turn's, or a program's that runs: which cannot be
    /// known, so it is taken for both.
    pub(super) fn agent_began(&self, id: &str, name: &str, parent: &str) {
        let mut agents = locked(&self.agents);
        let parents = (agents.values()).find(|(name, _)| name == parent);
        let chain = parents
            .map(|(_, chain)| chain.clone())
            .or_else(|| self.asked_for(name))
            .unwrap_or_else(|| {
                let mut chain = self.turns_chain();
                chain.extend(locked(&self.own_programs).values().flatten().cloned());
                chain
            });
        agents.insert(id.to_string(), (name.to_string(), chain));
    }

    /// What led to the step whose agent is called `name`. The hub puts a
    /// number after a name that is taken.
    fn asked_for(&self, name: &str) -> Option<Vec<String>> {
        let own = locked(&self.own_agents);
        let numbered = || {
            let (asked, number) = name.rsplit_once('-')?;
            number.parse::<u32>().ok()?;
            own.get(asked)
        };
        own.get(name).or_else(numbered).cloned()
    }

    /// It ended: its name, and what led to it.
    pub(super) fn agent_ended(&self, id: &str) -> Option<(String, Vec<String>)> {
        locked(&self.agents).remove(id)
    }

    /// What the rule `name` is for, as it says.
    pub(super) fn about(&self, name: &str) -> Option<String> {
        let runner = self.runner.get().and_then(WeakRunner::upgrade)?;
        let rule = (runner.rules().into_iter()).find(|rule| rule.name() == name)?;
        rule.description().map(str::to_string)
    }

    /// What the steps of `rule` cost today, with `more` added.
    pub(super) fn spend(&self, rule: &str, more: f64) -> f64 {
        let now = i64::try_from(self.now()).unwrap_or(i64::MAX);
        let day = chrono::DateTime::from_timestamp_millis(now)
            .map(|at| at.with_timezone(&chrono::Local).date_naive());
        let mut all = locked(&self.spent);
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
        let gone = || "no turn of the conversation read it".to_string();
        self.affords(step)?;
        locked(&self.prompts).insert(step.rule.clone(), step.chain.clone());
        let about = self.about(&step.rule);
        let letter = self
            .parts
            .inbox
            .follow(&step.rule, text::fired(step, about.as_deref()));
        let cost = letter.read().await.ok_or_else(gone)?;
        self.spend(&step.rule, cost);
        Ok(())
    }
}

pub(super) fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `max-daily-usd`, when the step has one.
pub(super) fn most_usd(with: &Map<String, Value>) -> Result<Option<f64>, String> {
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
        if let Some(end) = self.thinks(&step).await {
            return end;
        }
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

    /// A prompt waits for the turn that runs to end (E32); what may change
    /// something, until plan mode is off (E30).
    async fn ready(&self, work: &Work) {
        match work {
            Work::Uses { kind, .. } if kind == PROMPT => {
                let _ = self.turn.subscribe().wait_for(Option::is_none).await;
            }
            Work::Uses { kind, with, .. } if kind != CODE && !(kind == AGENT && writes(with)) => {}
            _ => {
                while self.parts.plan.is_on() {
                    tokio::time::sleep(PLAN_LOOK).await;
                }
            }
        }
    }

    fn now(&self) -> u64 {
        self.parts.clock.now_ms()
    }

    fn save(&self, saved: &Saved) {
        if let Some(records) = &self.records {
            let spent = locked(&self.spent).get(saved.name()).copied();
            records.kept(saved, spent.unwrap_or_default());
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
