//! Automations (PLAN D109): rules that wake the conversation, or run
//! commands without it, when something happens. The rules, their conditions
//! and the engine are the `haest-automations` crate, which knows nothing of
//! haest; this module is what stands between the two (feature
//! `automations`, setting `automations`).
//!
//! [`Automations`] is the conversation's one runner of them. What it gives
//! the crate is in program.rs: commands go through the conversation's
//! workspace, `prompt` steps into its inbox between turns, `job` triggers
//! read its background jobs, and with durable turns on each rule is kept in
//! the session file (record.rs). The model makes rules with the tools
//! (tools.rs) and reads the syntax in the `automations` skill (skill.rs);
//! the human has `/automations` (command.rs). text.rs is what both read.

mod command;
mod jobs;
mod program;
mod record;
mod session;
mod shell;
mod skill;
mod steps;
mod text;
mod tools;

use std::{collections::BTreeMap, time::Duration};

use haest_automations::{
    Host, Logged, Rule, RuleError, RunError, Runner, Status, StepKind, TriggerKind, rehearse,
};
use haest_core::error::BoxError;
use serde_json::{Map, Value};

pub(crate) use self::{
    command::automations_command,
    jobs::Followers,
    program::{Glue, Parts},
    session::{AgentEnds, TurnSaid},
    skill::automations_skill,
    steps::{READ_ONLY, Reach},
    tools::{Guard, automation_tools},
};
use crate::AutomationState;

/// The most rules a conversation holds.
const MAX_RULES: usize = 50;

/// How long a rule that names no `stop-after` lives: as long as a loop.
const LIFE_DAYS: u64 = crate::loops::LOOP_LIFE_DAYS;

/// The step kind that wakes main.
const PROMPT: &str = "prompt";

/// The step kind a subagent does.
const AGENT: &str = "agent";

/// The step kind that asks a small model yes or no.
const JUDGE: &str = "judge";

/// The step kind that runs a Code program.
const CODE: &str = "code";

/// A part of haest that a rule may use, where the conversation has it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Background jobs to listen to.
    Jobs,
    /// This machine: a sandbox has none of its files.
    Machine,
    Agents,
    Code,
}

impl Part {
    const ALL: [Self; 4] = [Self::Jobs, Self::Machine, Self::Agents, Self::Code];
}

/// What a rule may use in a conversation that has `parts`.
fn host(parts: &[Part]) -> Host {
    // The model obeys it, so it is the rule's own text; what the rule read
    // goes along as data.
    let prompt = StepKind::new().needs_written("prompt").spends();
    let host = Host::new()
        // The shell's line has the environment in it, for `ps` to show.
        .without_secrets()
        // Sent again after a crash: a prompt read twice does less harm than
        // one lost.
        .step(PROMPT, prompt.ends_job().costs().repeatable())
        .step("notify", StepKind::new().needs("text").repeatable())
        .step(
            JUDGE,
            (StepKind::new().needs_written("question"))
                .takes("model")
                .spends()
                .costs()
                .repeatable(),
        )
        .event(session::SESSION, session::events())
        .stop_after(Duration::from_secs(LIFE_DAYS * 24 * 60 * 60));
    let mut host = host;
    if parts.contains(&Part::Jobs) {
        host = host.hears(TriggerKind::Job);
    }
    if parts.contains(&Part::Agents) {
        let agent = (StepKind::new().needs_written("prompt"))
            .takes("description")
            .takes("model")
            .takes("schema")
            .takes_one_of("permissions", ["read", "write"])
            .takes_one_of("isolation", haest_tools::Isolation::WORDS.iter().copied())
            .spends();
        host = host.step(AGENT, agent.costs());
    }
    if parts.contains(&Part::Code) {
        host = host.step(CODE, StepKind::new().needs_written("code").spends());
    }
    if parts.contains(&Part::Machine) {
        return host;
    }
    (host.deaf_to(TriggerKind::File))
        .deaf_to(TriggerKind::Process)
        .deaf_to(TriggerKind::Socket)
}

/// The rule in the YAML file `text` as haest reads it, written out again:
/// what `haest automations check` shows.
///
/// # Errors
///
/// Everything that is wrong with it, a line each.
pub fn check_automation(text: &str) -> Result<String, BoxError> {
    Ok(Rule::from_yaml(text, &host(&Part::ALL))?
        .to_yaml()
        .to_string())
}

/// The conversation's rules: a cheap `Clone` whose clones are the one
/// runner. Main's tools and hooks and the runtime hold it; a subagent never
/// does.
#[derive(Clone)]
pub(crate) struct Automations {
    runner: Runner<Glue>,
    host: Host,
}

/// [`MAX_RULES`] are armed already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TooMany;

impl Automations {
    /// No rules yet; `glue` is how they reach the conversation.
    pub(crate) fn new(glue: Glue) -> Self {
        let (host, ui) = (host(&glue.parts()), glue.ui());
        let mut changed = glue.changes();
        let runner = Runner::new(glue);
        runner.program().know(runner.downgrade());
        let this = runner.downgrade();
        // Told by a task of its own: what changes a rule holds its lock.
        tokio::spawn(async move {
            while changed.changed().await.is_ok() {
                let Some(runner) = this.upgrade() else { break };
                let all: Vec<_> = (runner.rules().iter())
                    .filter_map(|rule| Some(info(rule, &runner.status(rule.name())?)))
                    .collect();
                drop(runner);
                ui.automations(&all);
            }
        });
        Self { runner, host }
    }

    /// Main's agents and tools, built after the rules were.
    pub(crate) fn reaches(&self, reach: Reach) {
        let _ = self.runner.program().reach.set(reach);
    }

    /// Who tells the rules of subagents.
    pub(crate) fn agent_ends(&self) -> AgentEnds {
        AgentEnds(self.runner.downgrade())
    }

    /// The rule in `json`, the keys of a rule's file.
    fn read(&self, json: &Value) -> Result<Rule, RuleError> {
        Rule::from_json(json, &self.host)
    }

    /// Arm `rule`, in the place of the one with its name.
    fn add(&self, rule: Rule) -> Result<(), TooMany> {
        let new = self.runner.status(rule.name()).is_none();
        if new && self.runner.rules().len() >= MAX_RULES {
            return Err(TooMany);
        }
        self.runner.add(rule);
        Ok(())
    }

    /// Take the rule `name` away and stop its runs; whether there was one.
    fn remove(&self, name: &str) -> bool {
        let there = self.runner.remove(name);
        if there {
            self.runner.program().taken_away(name);
        }
        there
    }

    /// Take every rule away: how many there were.
    pub(crate) fn remove_all(&self) -> usize {
        let rules = self.runner.rules();
        rules.iter().filter(|rule| self.remove(rule.name())).count()
    }

    /// Pause a rule, or go on with it; whether there is one.
    fn pause(&self, name: &str, pause: bool) -> bool {
        if pause {
            self.runner.pause(name);
        } else {
            self.runner.resume(name);
        }
        self.runner.status(name).is_some()
    }

    fn run(&self, name: &str, inputs: &Map<String, Value>) -> Result<(), RunError> {
        self.runner.run(name, inputs)
    }

    /// What `rule` would do now, a line each.
    async fn try_out(&self, rule: Rule) -> Vec<String> {
        let program = self.runner.program();
        rehearse(program, rule, &program.cwd()).await
    }

    fn get(&self, name: &str) -> Option<(Rule, Status)> {
        let rule = (self.runner.rules().into_iter()).find(|rule| rule.name() == name)?;
        Some((rule, self.runner.status(name)?))
    }

    /// Every rule and where it stands, by name.
    fn list(&self) -> Vec<(Rule, Status)> {
        let rules = self.runner.rules().into_iter();
        rules
            .filter_map(|rule| {
                let status = self.runner.status(rule.name())?;
                Some((rule, status))
            })
            .collect()
    }

    fn log(&self, name: &str) -> Vec<Logged> {
        self.runner.log(name)
    }

    fn now(&self) -> u64 {
        haest_automations::Program::now(self.runner.program())
    }

    /// Whether a rule says that a host which ends once it has nothing left
    /// to do is to wait for it (`hold: true`). Any other rule may never
    /// fire, and a host that waited for one would never end (T170).
    pub(crate) fn holds(&self) -> bool {
        (self.list().iter()).any(|(rule, at)| rule.holds() && (!at.paused || at.running > 0))
    }

    /// Whether a rule may still start a turn of main's.
    pub(crate) fn can_wake(&self) -> bool {
        (self.list().iter()).any(|(rule, at)| {
            (!at.paused || at.running > 0) && rule.uses().any(|kind| kind == PROMPT)
        })
    }

    /// A turn of main's begins: `prompt` steps wait for its end.
    pub(crate) fn turn_began(&self) {
        self.runner.program().turn_began();
    }

    /// Stop everything the rules run, as the conversation ends. What the
    /// session file keeps of them stays, for a resume.
    pub(crate) async fn stop(&self) {
        // A command that does not die keeps no host from ending.
        let _ = tokio::time::timeout(Duration::from_secs(3), self.runner.stop()).await;
    }

    /// The rules a resumed session kept go on as they stood; in a host that
    /// settles when idle (`dormant`: `-p`) none does, and the session keeps
    /// them for the next resume. The human is told of each.
    #[cfg(feature = "durable")]
    fn restore(&self, records: &[haest_core::run::ToolRecord], dormant: bool) {
        let hooks = self.runner.program().hooks();
        let kept = record::read(records);
        if kept.unreadable > 0 {
            hooks.warn(&format!(
                "{} automation(s) of this session do not read (a newer haest's, or an edited file): skipped.",
                kept.unreadable
            ));
        }
        if kept.rules.is_empty() {
            return;
        }
        let names: Vec<_> = kept.rules.iter().map(|r| r.name().to_string()).collect();
        if dormant {
            return hooks.info(&format!(
                "This session kept {} automation(s) ({}): none runs in this print-mode run, and a resume without -p runs them.",
                names.len(),
                names.join(", ")
            ));
        }
        for (saved, error) in self.runner.restore(kept.rules, [], &self.host) {
            hooks.warn(&format!(
                "Automation {} does not go on, this haest cannot run it: {error}",
                saved.name()
            ));
        }
        for (rule, status) in self.list() {
            let (name, line) = (rule.name(), status.at(self.now()));
            hooks.info(&format!("Automation {name} goes on: {line}."));
        }
    }
}

/// A resumed session's rules back ([`Automations::restore`]); with
/// automations off now, the human is told how many it kept.
#[cfg(feature = "durable")]
pub(crate) fn restore(
    hooks: &crate::RuntimeHooks,
    automations: Option<&Automations>,
    records: &[haest_core::run::ToolRecord],
    dormant: bool,
) {
    match automations {
        Some(automations) => automations.restore(records, dormant),
        None => {
            let kept = record::read(records).rules.len();
            if kept > 0 {
                hooks.warn(&format!(
                    "This session kept {kept} automation(s), and automations are off now (the `automations` setting): none goes on."
                ));
            }
        }
    }
}

/// A rule as a host shows it.
fn info(rule: &Rule, status: &Status) -> AutomationState {
    AutomationState {
        name: rule.name().to_string(),
        description: rule.description().map(str::to_string),
        paused: status.paused,
        running: status.running,
        runs: status.runs,
        next: status.next,
    }
}

/// `name=value` words as a run's inputs.
fn inputs(words: &[&str]) -> Option<Map<String, Value>> {
    let pairs: Option<BTreeMap<_, _>> = words.iter().map(|word| word.split_once('=')).collect();
    let pairs = pairs?.into_iter();
    Some(pairs.map(|(name, v)| (name.into(), v.into())).collect())
}

#[cfg(test)]
mod tests;
