//! `on` read: what a rule listens to.

use std::time::Duration;

use super::trigger::{
    EVERY_EVENT, Each, Fire, Heard, Input, InputKind, On, OwnTrigger, Poll, RunTypes, Schedule,
    Script, Stop, Trigger, TriggerKind,
};
use super::{
    reader::{At, Fields, Reader},
    scope::Scope,
};
use crate::{Cron, EventKind, Host, Zone, problem::ProblemKind, yaml::Value};

/// The keys of `on` beside the triggers.
const LIMITS: [&str; 4] = ["cooldown", "settle", "settle-max", "stop-after"];

/// A settling event waits at most this many times `settle`, unless
/// `settle-max` says otherwise.
const SETTLE_MOST: u32 = 20;

impl Reader<'_> {
    /// `at`, with the conditions there are `if` or not (a poll then fires on
    /// each change), and what shells the rule names for all its commands.
    pub(super) fn on(&mut self, at: &At<'_>, conditions: bool, shell: &Script) -> On {
        let before = self.problems.len();
        let mut on = self.triggers(at, conditions, shell);
        on.stop = on.stop.or(self.host.stop_after.map(Stop::After));
        if on.triggers.is_empty() && self.problems.len() == before {
            self.expected::<()>(at, "at least one trigger, as `schedule` or `poll`");
        }
        if !on.triggers.is_empty() && on.triggers.iter().all(is_quiet) {
            self.expected::<()>(at, "another trigger beside `quiet`: the one that is quiet");
        }
        on
    }

    fn triggers(&mut self, at: &At<'_>, conditions: bool, shell: &Script) -> On {
        let mut on = On::default();
        if !matches!(at.node.value, Value::Map(_)) {
            for item in at.items() {
                if let Some(name) = self.text(&item) {
                    self.trigger(name, &item, None, conditions, shell, &mut on.triggers);
                }
            }
            return on;
        }
        let host = self.host;
        let known: Vec<_> = trigger_names(host).chain(LIMITS).collect();
        let Some(fields) = self.map(at, &known) else {
            return on;
        };
        for (name, value) in fields.all().filter(|(name, _)| !LIMITS.contains(name)) {
            self.trigger(
                name,
                &value,
                Some(&value),
                conditions,
                shell,
                &mut on.triggers,
            );
        }
        let mut length = |key| fields.get(key).and_then(|at| self.duration(&at));
        on.cooldown = length("cooldown").unwrap_or_default();
        let (settle, most) = (length("settle"), length("settle-max"));
        on.settle = settle.map(|s| (s, most.unwrap_or(s * SETTLE_MOST).max(s)));
        if most.is_some() && fields.get("settle").is_none() {
            let key = "settle".into();
            self.wrong(&fields.at, ProblemKind::Missing { key });
        }
        self.merged_items(&fields);
        on.stop = fields.get("stop-after").and_then(|at| self.stop(&at));
        on
    }

    /// An `each` whose items would be made one.
    fn merged_items(&mut self, fields: &Fields<'_>) {
        if let Some(at) = fields.get("settle").filter(|_| self.each) {
            let (one, other) = ("poll.each".into(), "settle".into());
            self.wrong(&at, ProblemKind::Conflict { one, other });
        }
    }

    fn stop(&mut self, at: &At<'_>) -> Option<Stop> {
        let text = self.text(at)?;
        let after = super::duration::duration(text.strip_prefix('+').unwrap_or(text));
        (after.map(Stop::After))
            .or_else(|| super::duration::point(text, Zone::local()).map(Stop::At))
            .or_else(|| self.expected(at, "a length of time, as `7d`, or a date and time"))
    }

    /// The trigger `name`, set up by `with`: None where only its name is.
    fn trigger(
        &mut self,
        name: &str,
        at: &At<'_>,
        with: Option<&At<'_>>,
        conditions: bool,
        shell: &Script,
        found: &mut Vec<Trigger>,
    ) {
        let host = self.host;
        let nothing = crate::yaml::Node {
            line: at.node.line,
            value: Value::Empty,
        };
        let with = with.cloned();
        let named_alone = with.is_none();
        let with = with.unwrap_or(At {
            node: &nothing,
            place: at.place.clone(),
        });
        let Some(kind) = TriggerKind::ALL.into_iter().find(|k| k.name() == name) else {
            if let Some(kind) = host.events().get(name) {
                self.own_fields.extend(kind.fields.iter().cloned());
                self.own_fields.push("type".into());
                found.extend(self.own(name, kind, &with));
                return;
            }
            // In a map, `only` said so.
            if named_alone {
                let nearest = crate::problem::nearest(name, trigger_names(host));
                let key = name.into();
                self.wrong(at, ProblemKind::UnknownKey { key, nearest });
            }
            return;
        };
        self.triggers.push(kind);
        if !self.host.has_ears_for(kind) {
            let trigger = name.into();
            return self.wrong(at, ProblemKind::NotHeard { trigger });
        }
        match kind {
            TriggerKind::Schedule => {
                found.extend((with.items().iter()).filter_map(|one| self.schedule(one)));
            }
            TriggerKind::Poll => found.extend(self.poll(&with, conditions, shell)),
            TriggerKind::Command => found.extend(self.command(&with, shell)),
            TriggerKind::Job => found.extend(self.job(&with)),
            TriggerKind::File => found.extend(self.files(&with)),
            TriggerKind::Process => found.extend(self.process(&with)),
            TriggerKind::Socket => found.extend(self.socket(&with)),
            TriggerKind::RepositoryDispatch => {
                if let Some(fields) = self.map(&with, &["types"]) {
                    let types = fields.get("types").map(|at| self.texts(&at));
                    found.push(Trigger::RepositoryDispatch {
                        types: types.unwrap_or_default(),
                    });
                }
            }
            TriggerKind::WorkflowDispatch => found.extend(self.by_hand(&with)),
            TriggerKind::WorkflowRun => found.extend(self.rule_run(&with)),
            TriggerKind::Quiet => {
                let after = self.at_least_a_second(&with);
                found.extend(after.map(|after| Trigger::Quiet { after }));
            }
        }
    }

    fn own(&mut self, name: &str, kind: &EventKind, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["types"])?;
        let choices: Vec<_> = kind.types.iter().map(|t| (t.as_str(), t)).collect();
        let named = fields.get("types").map_or_else(Vec::new, |at| at.items());
        let types = (named.iter()).map(|item| self.one_of(item, &choices).cloned());
        let types = types.collect::<Option<_>>()?;
        Some(Trigger::Own(OwnTrigger {
            name: name.to_string(),
            types,
            fields: kind.fields.clone(),
        }))
    }

    fn schedule(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["cron", "timezone", "every", "at"])?;
        let zone = match fields.get("timezone") {
            Some(at) => match Zone::named(self.text(&at)?) {
                Some(zone) => zone,
                None => return self.expected(&at, "a time zone, as `Europe/Stockholm`"),
            },
            None => Zone::local(),
        };
        let (key, value) = self.one_key(&fields, &["cron", "every", "at"])?;
        Some(Trigger::Schedule(match key {
            "cron" => {
                let text = self.text(&value)?;
                match Cron::parse(text) {
                    Ok(cron) => Schedule::Cron(cron, zone),
                    Err(e) => return self.expected(&value, &format!("a cron expression: {e}")),
                }
            }
            "every" => Schedule::Every(self.at_least_a_second(&value)?),
            _ => {
                let text = self.text(&value)?;
                let what = "a date and time, as `2026-12-24T09:00`";
                match super::duration::point(text, zone) {
                    Some(at) => Schedule::At(at),
                    None => return self.expected(&value, what),
                }
            }
        }))
    }

    /// The one of `keys` that is given; exactly one must be.
    pub(super) fn one_key<'n>(
        &mut self,
        fields: &Fields<'n>,
        keys: &[&'static str],
    ) -> Option<(&'static str, At<'n>)> {
        let given: Vec<_> = (keys.iter())
            .filter_map(|key| Some((*key, fields.get(key)?)))
            .collect();
        match given.as_slice() {
            [one] => Some(one.clone()),
            [] => {
                let words: Vec<_> = keys.iter().map(|key| format!("`{key}`")).collect();
                self.expected(&fields.at, &format!("one with {}", words.join(" or ")))
            }
            [(one, _), (other, at), ..] => {
                let (one, other) = (one.to_string(), other.to_string());
                self.wrong(at, ProblemKind::Conflict { one, other });
                None
            }
        }
    }

    pub(super) fn at_least_a_second(&mut self, at: &At<'_>) -> Option<Duration> {
        match self.duration(at)? {
            short if short < Duration::from_secs(1) => self.expected(at, "at least `1s`"),
            long => Some(long),
        }
    }

    fn poll(&mut self, at: &At<'_>, conditions: bool, shell: &Script) -> Option<Trigger> {
        let keys = [
            "run",
            "shell",
            "working-directory",
            "every",
            "fire",
            "for",
            "each",
            "key",
            "initial",
        ];
        let fields = self.map(at, &keys)?;
        let command = self.shell(&fields, shell);
        let every = (self.needed(&fields, "every")).and_then(|at| self.at_least_a_second(&at));
        let fires = [
            ("rise", Fire::Rise),
            ("change", Fire::Change),
            ("every", Fire::Every),
        ];
        let fire = fields.get("fire").map(|at| self.one_of(&at, &fires));
        let hold = fields.get("for").map(|at| self.duration(&at));
        let each = fields.get("each").map(|list| self.each(&fields, &list));
        self.each |= each.is_some();
        for (key, needs) in [("key", "each"), ("initial", "each")] {
            if let Some(at) = fields.get(key).filter(|_| fields.get(needs).is_none()) {
                self.wrong(&at, ProblemKind::Missing { key: needs.into() });
            }
        }
        for key in ["fire", "for"] {
            if let Some(at) = fields.get(key).filter(|_| each.is_some()) {
                let (one, other) = ("each".into(), key.into());
                self.wrong(&at, ProblemKind::Conflict { one, other });
            }
        }
        Some(Trigger::Poll(Box::new(Poll {
            command: command?,
            every: every?,
            fire: fire.unwrap_or(Some(if conditions { Fire::Rise } else { Fire::Change }))?,
            hold: hold.unwrap_or(Some(Duration::ZERO))?,
            each: match each {
                Some(each) => Some(each?),
                None => None,
            },
        })))
    }

    fn each(&mut self, fields: &Fields<'_>, list: &At<'_>) -> Option<Each> {
        let mut scope = Scope {
            event: event_fields(&[TriggerKind::Poll]),
            ..Scope::default()
        };
        let list = self.condition(list, &scope);
        scope.item = true;
        let name = (self.needed(fields, "key")).and_then(|at| self.condition(&at, &scope));
        let choices = [("fire", true), ("learn", false)];
        let initial = fields.get("initial").map(|at| self.one_of(&at, &choices));
        Some(Each {
            list: list?,
            name: name?,
            initial: initial.unwrap_or(Some(false))?,
        })
    }

    /// `run`, `shell` and `working-directory`, the last two from `defaults`
    /// where they are not given.
    pub(super) fn shell(&mut self, fields: &Fields<'_>, defaults: &Script) -> Option<Script> {
        let shell = match fields.get("shell") {
            Some(at) => self.program(&at).map(Some),
            None => Some(defaults.shell.clone()),
        };
        let working_directory = match fields.get("working-directory") {
            Some(at) => self.text(&at).map(|dir| Some(dir.to_string())),
            None => Some(defaults.working_directory.clone()),
        };
        let run = self.needed(fields, "run")?;
        Some(Script {
            run: self.command_text(&run)?,
            shell: shell?,
            working_directory: working_directory?,
        })
    }

    /// A command, with no data in it.
    pub(super) fn command_text(&mut self, at: &At<'_>) -> Option<String> {
        let command = self.text(at)?;
        if command.contains("${{") {
            self.wrong(at, ProblemKind::Interpolated);
            return None;
        }
        Some(command.to_string())
    }

    /// `shell`: one program and nothing more, so that nothing hides in it.
    pub(super) fn program(&mut self, at: &At<'_>) -> Option<String> {
        let name = self.text(at)?;
        let good = |c: char| c.is_ascii_alphanumeric() || "_-+./".contains(c);
        if name.is_empty() || name.starts_with('-') || !name.chars().all(good) {
            return self.expected(at, "a shell's name or path alone, such as `bash`");
        }
        Some(name.to_string())
    }

    fn command(&mut self, at: &At<'_>, shell: &Script) -> Option<Trigger> {
        let fields = self.map(at, &["run", "shell", "working-directory", "types"])?;
        let command = self.shell(&fields, shell);
        let heard = self.heard(&fields)?;
        Some(Trigger::Command {
            command: command?,
            heard,
        })
    }

    fn job(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["id", "types"])?;
        let id = (self.needed(&fields, "id")).and_then(|at| self.text(&at));
        let heard = self.heard(&fields)?;
        Some(Trigger::Job {
            id: id?.to_string(),
            heard,
        })
    }

    /// `types: [line, end]`; `line` alone when not given.
    fn heard(&mut self, fields: &Fields<'_>) -> Option<Heard> {
        let given = self.types(fields, &["line", "end"])?;
        Some(Heard {
            lines: given.is_empty() || given.contains(&"line"),
            end: given.contains(&"end"),
        })
    }

    fn types(&mut self, fields: &Fields<'_>, known: &[&'static str]) -> Option<Vec<&'static str>> {
        let choices: Vec<_> = known.iter().map(|word| (*word, *word)).collect();
        let Some(at) = fields.get("types") else {
            return Some(Vec::new());
        };
        (at.items().iter())
            .map(|item| self.one_of(item, &choices))
            .collect()
    }

    fn rule_run(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["workflows", "types"])?;
        let rules = (self.needed(&fields, "workflows")).map(|at| self.texts(&at));
        let types = self.types(&fields, &["requested", "completed"])?;
        Some(Trigger::WorkflowRun {
            rules: rules?,
            types: RunTypes {
                requested: types.contains(&"requested"),
                completed: types.is_empty() || types.contains(&"completed"),
            },
        })
    }

    fn by_hand(&mut self, at: &At<'_>) -> Option<Trigger> {
        let fields = self.map(at, &["inputs"])?;
        let mut inputs = Vec::new();
        if let Some(at) = fields.get("inputs") {
            for (name, value) in self.open_map(&at)?.all() {
                self.inputs.push(name.to_string());
                inputs.extend(self.input(name, &value));
            }
        }
        Some(Trigger::WorkflowDispatch { inputs })
    }

    fn input(&mut self, name: &str, at: &At<'_>) -> Option<Input> {
        let fields = self.map(
            at,
            &["description", "required", "default", "type", "options"],
        )?;
        if let Some(at) = fields.get("description") {
            self.text(&at)?;
        }
        let kinds = [
            ("string", InputKind::Text),
            ("boolean", InputKind::Yes),
            ("number", InputKind::Number),
            ("choice", InputKind::Choice(Vec::new())),
        ];
        let words: Vec<_> = kinds.iter().map(|(word, kind)| (*word, kind)).collect();
        let kind = match fields.get("type") {
            Some(at) => self.one_of(&at, &words)?.clone(),
            None => InputKind::Text,
        };
        let kind = match kind {
            InputKind::Choice(_) => {
                let options = self.needed(&fields, "options")?;
                InputKind::Choice(self.texts(&options))
            }
            other => other,
        };
        let required = fields.get("required").map(|at| self.yes(&at));
        let default = match fields.get("default") {
            Some(at) => match kind.read(self.text(&at)?) {
                Some(value) => Some(value),
                None => return self.expected(&at, "a value of the input's own type"),
            },
            None => None,
        };
        Some(Input {
            name: name.to_string(),
            required: required.unwrap_or(Some(false))?,
            default,
            kind,
        })
    }
}

fn trigger_names(host: &Host) -> impl Iterator<Item = &str> {
    (TriggerKind::ALL.iter().map(|k| k.name())).chain(host.events().keys().map(String::as_str))
}

fn is_quiet(trigger: &Trigger) -> bool {
    matches!(trigger, Trigger::Quiet { .. })
}

/// The fields an event of any of `kinds` can have.
pub(super) fn event_fields(kinds: &[TriggerKind]) -> Vec<&'static str> {
    let mut fields = EVERY_EVENT.to_vec();
    for field in kinds.iter().flat_map(|kind| kind.fields()) {
        if !fields.contains(field) {
            fields.push(field);
        }
    }
    fields
}
