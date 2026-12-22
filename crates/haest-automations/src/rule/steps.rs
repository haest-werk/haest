//! `steps`: what a rule does, in GitHub Actions' keys. A `parallel` block is
//! read as what it stands for: background steps and a `wait` for them.

use std::time::Duration;

use super::{
    Script,
    reader::{At, Fields, Reader},
    scope::{Before, Scope},
    template::Template,
};
use crate::{
    StepKind,
    condition::Condition,
    problem::{ProblemKind, nearest},
    yaml::Value,
};

/// The most steps a rule may have.
const MAX_STEPS: usize = 100;

/// The most names of an `env`.
const MAX_ENV: usize = 100;

/// How long a step may take when it does not say, in minutes: GitHub's.
const TIMEOUT: u32 = 360;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Step {
    pub(crate) id: Option<String>,
    /// Its name, or its command's first line, or its kind.
    pub(crate) label: String,
    pub(crate) condition: Option<Condition>,
    pub(crate) action: Action,
    pub(crate) continue_on_error: bool,
    pub(crate) timeout: Duration,
    pub(crate) background: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    Run {
        script: Script,
        env: Vec<(String, Template)>,
    },
    Uses {
        kind: String,
        with: Vec<(String, Template)>,
        repeatable: bool,
    },
    /// Until the steps at these places have ended.
    Wait(Vec<usize>),
    /// Stop the step at this place.
    Cancel(usize),
}

/// The keys that say what a step is.
const ACTIONS: [&str; 6] = ["run", "uses", "wait", "wait-all", "cancel", "parallel"];
/// Those any step that runs something may have.
const COMMON: [&str; 6] = [
    "id",
    "name",
    "if",
    "continue-on-error",
    "timeout-minutes",
    "background",
];

/// The steps as far as they are read.
pub(super) struct Steps<'s> {
    pub(super) steps: Vec<Step>,
    before: Vec<Before>,
    /// The background steps no `wait` came for yet, with or without an id.
    open: Vec<usize>,
    scope: Scope<'s>,
    shell: &'s Script,
    env: &'s [(String, Template)],
    /// The step that ended the job, by kind.
    ended: Option<String>,
    /// It was said that there are too many.
    full: bool,
}

impl<'s> Steps<'s> {
    pub(super) fn new(scope: Scope<'s>, shell: &'s Script, env: &'s [(String, Template)]) -> Self {
        Self {
            steps: Vec::new(),
            before: Vec::new(),
            open: Vec::new(),
            scope,
            shell,
            env,
            ended: None,
            full: false,
        }
    }

    fn scope(&self) -> Scope<'_> {
        Scope {
            steps: Some(&self.before),
            ..self.scope.clone()
        }
    }

    /// The background step with the id at `at`.
    fn background(&mut self, reader: &mut Reader<'_>, at: &At<'_>) -> Option<usize> {
        let id = reader.name(at, false)?;
        let kind = match self.before.iter().find(|s| s.id == id) {
            None => ProblemKind::NoSuchStep { id },
            Some(step) if !self.steps[step.at].background => ProblemKind::NotInBackground { id },
            Some(step) => return Some(step.at),
        };
        reader.wrong(at, kind);
        None
    }
}

/// Whether an environment variable says which program runs, or what a shell
/// or a loader reads before the command: data never goes into one. It names
/// those of the shells and the common languages; a tool may have others.
fn chooses(name: &str) -> bool {
    const NAMES: [&str; 18] = [
        "BASHOPTS",
        "BASH_ENV",
        "CDPATH",
        "ENV",
        "GIT_SSH_COMMAND",
        "IFS",
        "NODE_OPTIONS",
        "NODE_PATH",
        "PATH",
        "PERL5LIB",
        "PERL5OPT",
        "PROMPT_COMMAND",
        "PS4",
        "PYTHONPATH",
        "RUBYLIB",
        "RUBYOPT",
        "SHELLOPTS",
        "ZDOTDIR",
    ];
    NAMES.contains(&name) || name.starts_with("LD_") || name.starts_with("DYLD_")
}

impl Reader<'_> {
    pub(super) fn steps(&mut self, at: &At<'_>, steps: &mut Steps<'_>) {
        let before = self.problems.len();
        for item in at.items() {
            if let Some(kind) = steps.ended.take() {
                self.wrong(&item, ProblemKind::EndsTheJob { kind });
            }
            self.step(&item, steps, false);
            if steps.full {
                return;
            }
        }
        if steps.steps.is_empty() && self.problems.len() == before {
            self.expected::<()>(at, "at least one step");
        }
    }

    /// One step; `parallel` for one inside such a block.
    fn step(&mut self, at: &At<'_>, steps: &mut Steps<'_>, parallel: bool) {
        if steps.steps.len() >= MAX_STEPS {
            if !std::mem::replace(&mut steps.full, true) {
                self.expected::<()>(at, &format!("one of {MAX_STEPS} steps at most"));
            }
            return;
        }
        let Some(fields) = self.open_map(at) else {
            return;
        };
        let actions = if parallel {
            &ACTIONS[..2]
        } else {
            &ACTIONS[..]
        };
        let Some((action, value)) = self.one_key(&fields, actions) else {
            return;
        };
        let label = match action {
            "run" | "uses" | "parallel" => None,
            _ => fields.get("name").and_then(|at| self.text(&at)),
        };
        let label = label.unwrap_or(action);
        match action {
            "run" | "uses" => self.work(&fields, action, steps, parallel),
            "parallel" => {
                self.only(&fields, &["parallel"]);
                let first = steps.steps.len();
                for item in value.items() {
                    self.step(&item, steps, true);
                }
                self.wait(label, (first..steps.steps.len()).collect(), steps);
            }
            "wait" => {
                self.only(&fields, &["wait", "name"]);
                let found: Vec<_> = (value.items().iter())
                    .filter_map(|item| steps.background(self, item))
                    .collect();
                self.wait(label, found, steps);
            }
            "wait-all" => {
                self.only(&fields, &["wait-all", "name"]);
                match &value.node.value {
                    Value::Empty => {}
                    Value::Text(word) if word == "true" || word == "null" => {}
                    _ => self
                        .expected::<()>(&value, "nothing after it")
                        .unwrap_or(()),
                }
                self.wait(label, steps.open.clone(), steps);
            }
            _ => {
                self.only(&fields, &["cancel", "name"]);
                if let Some(found) = steps.background(self, &value) {
                    let step = Step::plain(label, Action::Cancel(found));
                    steps.steps.push(step);
                }
            }
        }
    }

    fn wait(&mut self, label: &str, on: Vec<usize>, steps: &mut Steps<'_>) {
        steps.open.retain(|open| !on.contains(open));
        for step in steps.before.iter_mut().filter(|s| on.contains(&s.at)) {
            step.ended = true;
        }
        steps.steps.push(Step::plain(label, Action::Wait(on)));
    }

    /// A step that does something: `run` or `uses`.
    fn work(&mut self, fields: &Fields<'_>, action: &str, steps: &mut Steps<'_>, parallel: bool) {
        let mut keys = COMMON.to_vec();
        keys.extend(match action {
            "run" => ["run", "env", "shell", "working-directory"].as_slice(),
            _ => ["uses", "with"].as_slice(),
        });
        self.only(fields, &keys);
        let scope = steps.scope();
        let id = fields.get("id").and_then(|at| {
            let id = self.name(&at, false)?;
            if steps.before.iter().any(|s| s.id == id) {
                self.wrong(&at, ProblemKind::RepeatedId { id });
                return None;
            }
            Some(id)
        });
        let name = fields.get("name").and_then(|at| self.text(&at));
        let condition = fields.get("if").and_then(|at| self.condition(&at, &scope));
        let continue_on_error = fields.get("continue-on-error").and_then(|at| self.yes(&at));
        let minutes = (fields.get("timeout-minutes")).and_then(|at| self.number(&at, 60 * 24 * 7));
        let background = fields.get("background").map(|at| (self.yes(&at), at));
        if let Some((_, at)) = background.as_ref().filter(|_| parallel) {
            let (one, other) = ("parallel".into(), "background".into());
            self.wrong(at, ProblemKind::Conflict { one, other });
        }
        let background = parallel || matches!(background, Some((Some(true), _)));
        let made = if action == "run" {
            let (script, env) = (self.shell(fields, steps.shell), self.env(fields, &scope));
            script.map(|script| {
                let label = script.run.lines().next().unwrap_or_default().to_string();
                let mut all = steps.env.to_vec();
                all.retain(|(name, _)| env.iter().all(|(own, _)| own != name));
                all.extend(env);
                (label, Action::Run { script, env: all }, false)
            })
        } else {
            self.uses(fields, &scope)
        };
        // The rule does not load then. Its id is one all the same, or each
        // use of it would be said to be wrong too.
        let (label, action, ends_job) =
            made.unwrap_or_else(|| (String::new(), Action::Wait(Vec::new()), false));
        if ends_job {
            let kind = label.clone();
            if background || !steps.open.is_empty() {
                self.wrong(&fields.at, ProblemKind::EndsTheJob { kind });
            } else {
                steps.ended = Some(kind);
            }
        }
        let at = steps.steps.len();
        steps.open.extend(background.then_some(at));
        steps.before.extend((id.clone()).map(|id| Before {
            id,
            at,
            ended: !background,
        }));
        steps.steps.push(Step {
            id,
            label: name.map_or(label, str::to_string),
            condition,
            action,
            continue_on_error: continue_on_error.unwrap_or(false),
            timeout: Duration::from_secs(60) * minutes.unwrap_or(TIMEOUT),
            background,
        });
    }

    /// `env`: names a shell takes.
    pub(super) fn env(
        &mut self,
        fields: &Fields<'_>,
        scope: &Scope<'_>,
    ) -> Vec<(String, Template)> {
        let Some(at) = fields.get("env") else {
            return Vec::new();
        };
        if matches!(&at.node.value, Value::Map(entries) if entries.len() > MAX_ENV) {
            self.expected::<()>(&at, &format!("{MAX_ENV} names at most"));
            return Vec::new();
        }
        let entries = self.entries(&at, scope).unwrap_or_default();
        for (name, value) in &entries {
            let good = (name.chars()).all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit());
            if !good || name.is_empty() {
                self.expected::<()>(&at, &format!("names a shell takes: `{name}` is not one"));
            }
            if chooses(name) && !matches!(value, Template::Plain(_)) {
                self.wrong(&at, ProblemKind::ChoosesWhatRuns { name: name.clone() });
            }
        }
        entries
    }

    /// `uses` with its `with`, checked against what the host says it takes:
    /// its kind, what it does, and whether that ends the job.
    fn uses(&mut self, fields: &Fields<'_>, scope: &Scope<'_>) -> Option<(String, Action, bool)> {
        let at = fields.get("uses")?;
        let kind = self.name(&at, true)?;
        let host = self.host;
        let Some(does) = host.kinds().get(&kind) else {
            let known = || host.kinds().keys().map(String::as_str);
            let unknown = ProblemKind::UnknownStepKind {
                nearest: nearest(&kind, known()),
                known: known().map(str::to_string).collect(),
                kind,
            };
            self.wrong(&at, unknown);
            return None;
        };
        let StepKind { needs, takes, .. } = does;
        let action = |with| Action::Uses {
            kind: kind.clone(),
            with,
            repeatable: does.repeatable,
        };
        let Some(with) = fields.get("with") else {
            for name in needs {
                let key = format!("with.{name}");
                self.wrong(&fields.at, ProblemKind::Missing { key });
            }
            return needs
                .is_empty()
                .then(|| (kind.clone(), action(Vec::new()), does.ends_job));
        };
        let keys: Vec<_> = needs.iter().chain(takes).map(String::as_str).collect();
        let given = self.map(&with, &keys)?;
        for name in needs {
            self.needed(&given, name);
        }
        let entries = self.entries(&with, scope)?;
        for (name, value) in &entries {
            if does.written.contains(name) && !matches!(value, Template::Plain(_)) {
                let at = given.get(name).unwrap_or(with);
                return self.expected(&at, "written here: no `${{ }}`");
            }
        }
        for (name, words) in &does.choices {
            let written = entries.iter().find(|(key, _)| key == name);
            if let (Some((_, Template::Plain(_))), Some(at)) = (written, given.get(name)) {
                let words: Vec<_> = words.iter().map(|word| (word.as_str(), ())).collect();
                self.one_of(&at, &words)?;
            }
        }
        let with = action(entries);
        Some((kind, with, does.ends_job))
    }
}

impl Step {
    /// One that only orders the others.
    fn plain(label: &str, action: Action) -> Self {
        Self {
            id: None,
            label: label.to_string(),
            condition: None,
            action,
            continue_on_error: false,
            timeout: Duration::ZERO,
            background: false,
        }
    }
}
