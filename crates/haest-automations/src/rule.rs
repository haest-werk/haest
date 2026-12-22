//! A rule: `on` some event, `if` conditions hold, do `steps`.

mod duration;
mod on;
mod reader;
mod scope;
mod secrets;
mod steps;
mod template;
mod trigger;
mod watch;

pub(crate) use secrets::{Secret, Var};
pub(crate) use steps::{Action, Step};
pub(crate) use template::Template;
pub(crate) use trigger::{ANSWER, EVERY_EVENT, Each, Fire, On, Poll, Schedule, Stop, Trigger};
pub use trigger::{Command, Script, TriggerKind};
pub use watch::{Change, ChangeKind, Files, Watch};
pub(crate) use watch::{FileTrigger, MAX_PATHS};
#[cfg(feature = "runner")]
pub(crate) use watch::{at_home, glob};

use serde_json::Value;

use crate::{
    Host, RuleError,
    condition::Condition,
    problem::{Problem, ProblemKind},
    yaml::{self, Node},
};
use on::event_fields;
use reader::{At, Fields, Reader};
use scope::Scope;
use steps::Steps;

/// How often an hour a rule with a costly step may run when it does not say.
const COSTLY_PER_HOUR: u32 = 12;

/// The same for any other rule.
const PER_HOUR: u32 = 60;

/// An automation, read and checked: every key, name, step and expression in
/// it is one this crate and the [`Host`] know.
///
/// # Examples
///
/// ```
/// use haest_automations::{Host, Rule, StepKind};
///
/// let host = Host::new().step("slack", StepKind::new().needs("text"));
/// let rule = Rule::from_yaml(
///     r#"
/// name: disk-full
/// on:
///   poll:
///     run: df -P / | awk 'NR==2 { print $5+0 }'
///     every: 5m
/// if: event.json > 90
/// steps:
///   - uses: slack
///     with: { text: "The disk is filling up" }
/// "#,
///     &host,
/// )?;
/// assert_eq!(rule.name(), "disk-full");
///
/// // Everything wrong is said at once, each with its line.
/// let wrong = Rule::from_yaml("name: x\non: pol\nsteps:\n  - uses: slak\n", &host);
/// assert!(wrong.unwrap_err().to_string().contains("line 4"));
/// # Ok::<(), haest_automations::RuleError>(())
/// ```
#[derive(Debug, Clone)]
pub struct Rule {
    pub(crate) name: String,
    description: Option<String>,
    pub(crate) on: On,
    pub(crate) conditions: Vec<Condition>,
    pub(crate) concurrency: Concurrency,
    /// How often it may be in one chain of causes: more than once is a loop.
    pub(crate) max_chain: u32,
    /// None: a schedule alone sets the pace.
    pub(crate) max_per_hour: Option<u32>,
    hold: bool,
    secrets: Vec<Secret>,
    pub(crate) steps: Vec<Step>,
    pub(crate) yaml: String,
}

/// What happens when a rule fires while another run of its group is going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Concurrency {
    pub(crate) group: String,
    pub(crate) then: Then,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Then {
    /// One waits; the events of later ones go to it.
    Merge,
    /// Every one waits its turn.
    Queue,
    /// The new one takes its place.
    Cancel,
}

/// Two rules that say the same are the same, whatever the comments and the
/// layout of their files.
impl PartialEq for Rule {
    fn eq(&self, other: &Self) -> bool {
        // Named one by one, so that a new field is not forgotten here.
        let Self {
            name,
            description,
            on,
            conditions,
            concurrency,
            max_chain,
            max_per_hour,
            hold,
            secrets,
            steps,
            yaml: _,
        } = self;
        (name, description, on, conditions)
            == (
                &other.name,
                &other.description,
                &other.on,
                &other.conditions,
            )
            && (concurrency, max_chain, max_per_hour, hold, secrets, steps)
                == (
                    &other.concurrency,
                    &other.max_chain,
                    &other.max_per_hour,
                    &other.hold,
                    &other.secrets,
                    &other.steps,
                )
    }
}

impl Rule {
    /// The rule in `text`, a YAML file.
    ///
    /// # Errors
    ///
    /// Everything that is wrong with it. YAML that could mean something
    /// other than it says is refused too: a value cut off by a ` #`, one that
    /// starts with `!`.
    pub fn from_yaml(text: &str, host: &Host) -> Result<Self, RuleError> {
        read(&yaml::read(text)?, host)
    }

    /// The rule in `json`, the same keys as in a file. A `null` is a key
    /// that is not there.
    ///
    /// # Errors
    ///
    /// Everything that is wrong with it.
    pub fn from_json(json: &serde_json::Value, host: &Host) -> Result<Self, RuleError> {
        let problem = |what| Problem {
            line: None,
            place: String::new(),
            kind: ProblemKind::Expected { what },
        };
        let written = Node::from_json(json)
            .map_err(|what| RuleError::Problems(vec![problem(what)]))?
            .write();
        Self::from_yaml(&written, host).map_err(|error| match error {
            // Its lines are those of a file nobody has seen.
            RuleError::Problems(mut problems) => {
                problems.iter_mut().for_each(|p| p.line = None);
                RuleError::Problems(problems)
            }
            other => other,
        })
    }

    /// The rule as a file. It reads back as the same rule; comments and
    /// layout are not kept.
    pub fn to_yaml(&self) -> &str {
        &self.yaml
    }

    /// Its name: letters, digits, `-` and `_`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What it is for, when it says so.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// `hold: true`: a program that would end once it has nothing left to do
    /// is asked to stay for this rule.
    pub fn holds(&self) -> bool {
        self.hold
    }

    /// The kinds of its `uses` steps, in order.
    pub fn uses(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().filter_map(|step| match &step.action {
            Action::Uses { kind, .. } => Some(kind.as_str()),
            _ => None,
        })
    }

    /// What its `uses` steps of `kind` have written out for `name` under
    /// `with`: for a program that has it approved before the rule runs.
    pub fn written(&self, kind: &str, name: &str) -> impl Iterator<Item = &Value> {
        (self.steps.iter())
            .filter_map(move |step| match &step.action {
                Action::Uses { kind: is, with, .. } if is == kind => Some(with),
                _ => None,
            })
            .flatten()
            .filter_map(move |(key, value)| match value {
                Template::Plain(value) if key == name => Some(value),
                _ => None,
            })
    }

    /// Every command it runs: its triggers', those that print its `secrets`,
    /// then its steps', each as it
    /// stands in the rule, with no input. No data is ever put into one, so
    /// what is approved here is what runs. Data reaches its environment
    /// alone: such a value is the `${{ }}` here, and never the value of a
    /// name that says what runs (`PATH`, `BASH_ENV`, `LD_PRELOAD`).
    pub fn commands(&self) -> impl Iterator<Item = Command> {
        let triggers = self.on.triggers.iter().filter_map(|trigger| match trigger {
            Trigger::Poll(poll) => Some(Command::new(poll.command.clone())),
            Trigger::Command { command, .. } => Some(Command::new(command.clone())),
            _ => None,
        });
        let secrets = self.secrets.iter();
        let secrets = secrets.map(|secret| Command::new(secret.command.clone()));
        triggers
            .chain(secrets)
            .chain(self.steps.iter().filter_map(|step| {
                match &step.action {
                    Action::Run { script, env } => Some(Command {
                        env: (env.iter())
                            .map(|(name, value)| (name.clone(), value.written()))
                            .collect(),
                        ..Command::new(script.clone())
                    }),
                    _ => None,
                }
            }))
    }
}

const KEYS: [&str; 12] = [
    "name",
    "description",
    "on",
    "if",
    "env",
    "defaults",
    "concurrency",
    "max-chain",
    "max-per-hour",
    "hold",
    "secrets",
    "steps",
];

fn read(root: &Node, host: &Host) -> Result<Rule, RuleError> {
    let mut reader = Reader::new(host);
    let rule = reader.rule(root);
    match rule {
        // What is saved must load again, and it is longer than what was read
        // when that had its lists in `[]`.
        Some(rule) if rule.yaml.len() > yaml::MAX_BYTES => Err(yaml::YamlError::TooLong.into()),
        Some(rule) if reader.problems.is_empty() => Ok(rule),
        _ => Err(RuleError::Problems(reader.problems)),
    }
}

impl Reader<'_> {
    fn rule(&mut self, root: &Node) -> Option<Rule> {
        let at = At {
            node: root,
            place: String::new(),
        };
        let fields = self.map(&at, &KEYS)?;
        let name = (self.needed(&fields, "name")).and_then(|at| self.name(&at, true));
        let description = fields.get("description").and_then(|at| self.text(&at));
        let shell = self.defaults(&fields);
        let conditions = fields.get("if");
        let on = (self.needed(&fields, "on"))
            .map(|at| self.on(&at, conditions.is_some(), &shell))
            .unwrap_or_default();

        let host = self.host;
        let (each, inputs) = (self.each, self.inputs.clone());
        let own = self.own_fields.clone();
        let event = event_fields(&self.triggers).into_iter();
        let mut scope = Scope {
            event: event.chain(own.iter().map(String::as_str)).collect(),
            item: each,
            inputs: inputs.iter().map(String::as_str).collect(),
            host: host.data_names().collect(),
            steps: None,
        };
        let conditions: Vec<_> = (conditions.iter().flat_map(At::items))
            .filter_map(|at| self.condition(&at, &scope))
            .collect();
        let others = (self.triggers.iter()).filter(|kind| **kind != TriggerKind::Poll);
        let others = others.flat_map(|kind| kind.fields()).copied();
        let others: Vec<_> = others.chain(own.iter().map(String::as_str)).collect();
        (scope.event).retain(|f| !each || !ANSWER.contains(f) || others.contains(f));
        let secrets = self.secrets(&fields, &shell);
        let env = self.env(&fields, &scope, &secrets);
        let mut steps = Steps::new(scope, &shell, &env, &secrets);
        if let Some(at) = self.needed(&fields, "steps") {
            self.steps(&at, &mut steps);
        }
        let steps = steps.steps;

        let mut number = |key| fields.get(key).and_then(|at| self.number(&at, 10_000));
        let max_chain = number("max-chain").unwrap_or(1);
        let costs = steps.iter().any(|step| match &step.action {
            Action::Uses { kind, .. } => host.kinds()[kind].costs,
            _ => false,
        });
        let paced = (on.triggers.iter()).all(|t| matches!(t, Trigger::Schedule(_)));
        let max_per_hour = number("max-per-hour").or_else(|| {
            let most = if costs { COSTLY_PER_HOUR } else { PER_HOUR };
            (!paced).then_some(most)
        });
        let hold = fields.get("hold").and_then(|at| self.yes(&at));
        let name = name?;
        Some(Rule {
            concurrency: self.concurrency(&fields, &name, each)?,
            name,
            description: description.map(str::to_string),
            on,
            conditions,
            max_chain,
            max_per_hour,
            hold: hold.unwrap_or_default(),
            steps,
            secrets,
            yaml: root.write(),
        })
    }

    fn defaults(&mut self, fields: &Fields<'_>) -> Script {
        let mut shell = Script::default();
        let run = (fields.get("defaults"))
            .and_then(|at| self.map(&at, &["run"]))
            .and_then(|defaults| defaults.get("run"))
            .and_then(|at| self.map(&at, &["shell", "working-directory"]));
        if let Some(run) = run {
            shell.shell = run.get("shell").and_then(|at| self.program(&at));
            shell.working_directory = (run.get("working-directory"))
                .and_then(|at| self.text(&at))
                .map(str::to_string);
        }
        shell
    }

    /// `concurrency`: a group's name, or a map. A rule with nothing is a
    /// group of its own; one that takes each item once queues them all.
    fn concurrency(&mut self, fields: &Fields<'_>, name: &str, each: bool) -> Option<Concurrency> {
        let mut found = Concurrency {
            group: name.to_string(),
            then: if each { Then::Queue } else { Then::Merge },
        };
        let Some(at) = fields.get("concurrency") else {
            return Some(found);
        };
        if !matches!(at.node.value, yaml::Value::Map(_)) {
            found.group = self.text(&at)?.to_string();
            return Some(found);
        }
        let fields = self.map(&at, &["group", "cancel-in-progress", "queue"])?;
        if let Some(at) = fields.get("group") {
            found.group = self.text(&at)?.to_string();
        }
        let choices = [("single", Then::Merge), ("max", Then::Queue)];
        let queue = fields
            .get("queue")
            .map(|at| (self.one_of(&at, &choices), at));
        let cancel = fields.get("cancel-in-progress").map(|at| self.yes(&at));
        match (queue, cancel) {
            (Some((Some(Then::Queue), at)), Some(Some(true))) => {
                let (one, other) = ("queue: max".into(), "cancel-in-progress".into());
                self.wrong(&at, ProblemKind::Conflict { one, other });
            }
            (_, Some(Some(true))) if each => {
                let (one, other) = ("poll.each".into(), "cancel-in-progress".into());
                self.wrong(&at, ProblemKind::Conflict { one, other });
            }
            (_, Some(Some(true))) => found.then = Then::Cancel,
            (Some((Some(then), _)), _) => found.then = then,
            _ => {}
        }
        Some(found)
    }
}

#[cfg(test)]
mod tests;
