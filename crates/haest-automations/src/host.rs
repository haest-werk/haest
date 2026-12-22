//! What the program that runs the rules can do: checked when a rule is
//! read, so a rule that loads is one that can run.

use std::{collections::BTreeMap, time::Duration};

use crate::rule::TriggerKind;

/// The step kinds a program has for `uses`, what it hears, and the data of
/// its own that conditions may read.
///
/// `run` steps, `uses: dispatch` and `uses: exit` need no word here, nor do the triggers
/// this crate answers for itself.
///
/// # Examples
///
/// ```
/// use haest_automations::{EventKind, Host, StepKind};
///
/// let host = Host::new()
///     .step("slack", StepKind::new().needs("text").takes("channel"))
///     .event("order", EventKind::new().types(["paid", "sent"]).fields(["total"]))
///     .data("load");
/// # let _ = host;
/// ```
#[derive(Debug, Clone)]
pub struct Host {
    kinds: BTreeMap<String, StepKind>,
    events: BTreeMap<String, EventKind>,
    hears: Vec<TriggerKind>,
    data: Vec<String>,
    pub(crate) stop_after: Option<Duration>,
    pub(crate) secrets: bool,
}

impl Default for Host {
    fn default() -> Self {
        let dispatch = StepKind::new().needs("event-type").takes("client-payload");
        let exit = StepKind::new()
            .or_one_of("status", ["success", "warning", "failure"])
            .takes("message");
        Self {
            kinds: BTreeMap::from([
                ("dispatch".to_string(), dispatch),
                ("exit".to_string(), exit),
            ]),
            events: BTreeMap::new(),
            hears: TriggerKind::ALL
                .into_iter()
                .filter(|kind| *kind != TriggerKind::Job)
                .collect(),
            data: Vec::new(),
            stop_after: None,
            secrets: true,
        }
    }
}

impl Host {
    /// A host with no step kind of its own.
    pub fn new() -> Self {
        Self::default()
    }

    /// With `kind` for `uses: <name>`.
    #[must_use]
    pub fn step(mut self, name: impl Into<String>, kind: StepKind) -> Self {
        self.kinds.insert(name.into(), kind);
        self
    }

    /// With events of its own: what stands as `<name>` under `on`, and what
    /// it [emits](crate::Engine::emit). A name that is a [`TriggerKind`]'s
    /// stays that one's.
    #[must_use]
    pub fn event(mut self, name: impl Into<String>, kind: EventKind) -> Self {
        self.events.insert(name.into(), kind);
        self
    }

    /// One that hears `trigger` too.
    #[must_use]
    pub fn hears(mut self, trigger: TriggerKind) -> Self {
        if !self.hears.contains(&trigger) {
            self.hears.push(trigger);
        }
        self
    }

    /// One that does not hear `trigger`.
    #[must_use]
    pub fn deaf_to(mut self, trigger: TriggerKind) -> Self {
        self.hears.retain(|heard| *heard != trigger);
        self
    }

    /// With data of its own under `name`, which conditions may read.
    #[must_use]
    pub fn data(mut self, name: impl Into<String>) -> Self {
        self.data.push(name.into());
        self
    }

    /// A rule that names no `stop-after` is over this long after it was
    /// made. Without this it goes on until it is removed.
    #[must_use]
    pub fn stop_after(mut self, life: Duration) -> Self {
        self.stop_after = Some(life);
        self
    }

    /// One whose rules have no `secrets`: it runs commands where their
    /// environment can be read, or keeps what they are given.
    #[must_use]
    pub fn without_secrets(mut self) -> Self {
        self.secrets = false;
        self
    }

    pub(crate) fn kinds(&self) -> &BTreeMap<String, StepKind> {
        &self.kinds
    }

    pub(crate) fn events(&self) -> &BTreeMap<String, EventKind> {
        &self.events
    }

    pub(crate) fn has_ears_for(&self, trigger: TriggerKind) -> bool {
        self.hears.contains(&trigger)
    }

    pub(crate) fn data_names(&self) -> impl Iterator<Item = &str> {
        self.data.iter().map(String::as_str)
    }
}

/// Events a program tells of itself: the `types` a rule may ask for, and the
/// fields a condition may read beside `type`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventKind {
    pub(crate) types: Vec<String>,
    pub(crate) fields: Vec<String>,
}

impl EventKind {
    /// Events that say no more than that they are there.
    pub fn new() -> Self {
        Self::default()
    }

    /// Each is of one of these types.
    #[must_use]
    pub fn types(mut self, types: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.types.extend(types.into_iter().map(Into::into));
        self
    }

    /// They have these fields; one that says nothing of a field has `null`.
    #[must_use]
    pub fn fields(mut self, fields: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.fields.extend(fields.into_iter().map(Into::into));
        self
    }
}

/// A kind of step a program adds: what goes under its `with`, and what is
/// particular about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is a thing of its own that a kind says, and a method sets"
)]
pub struct StepKind {
    pub(crate) needs: Vec<String>,
    pub(crate) takes: Vec<String>,
    /// Of these, the ones no `${{ }}` may stand for.
    pub(crate) written: Vec<String>,
    /// What some of them may be, where the rule writes it out.
    pub(crate) choices: Vec<(String, Vec<String>)>,
    pub(crate) ends_job: bool,
    pub(crate) costs: bool,
    pub(crate) spends: bool,
    pub(crate) repeatable: bool,
}

impl StepKind {
    /// A step that takes nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Its `with` must have `name`.
    #[must_use]
    pub fn needs(mut self, name: impl Into<String>) -> Self {
        self.needs.push(name.into());
        self
    }

    /// Its `with` may have `name`.
    #[must_use]
    pub fn takes(mut self, name: impl Into<String>) -> Self {
        self.takes.push(name.into());
        self
    }

    /// Its `with` must have `name`, written out in the rule: a `${{ }}`, which
    /// may be data from outside, is refused there. For what the step obeys.
    #[must_use]
    pub fn needs_written(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.written.push(name.clone());
        self.needs(name)
    }

    /// Its `with` may have `name`, written out in the rule.
    #[must_use]
    pub fn takes_written(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.written.push(name.clone());
        self.takes(name)
    }

    /// Its `with` may have `name`, written out in the rule as one of `words`:
    /// no data from outside picks one.
    #[must_use]
    pub fn takes_one_of(
        mut self,
        name: impl Into<String>,
        words: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let name = name.into();
        self.written.push(name.clone());
        self.or_one_of(name, words)
    }

    /// The same for one that a `${{ }}` may stand for: what it gives is the
    /// step's to check.
    pub(crate) fn or_one_of(
        mut self,
        name: impl Into<String>,
        words: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let name = name.into();
        let words = words.into_iter().map(Into::into).collect();
        self.choices.push((name.clone(), words));
        self.takes(name)
    }

    /// Its result is not seen by the job, so it must be the last step.
    #[must_use]
    pub fn ends_job(mut self) -> Self {
        self.ends_job = true;
        self
    }

    /// It costs money or attention: a rule with such a step runs 12 times an
    /// hour at most, unless it says otherwise (`max-per-hour`).
    #[must_use]
    pub fn costs(mut self) -> Self {
        self.costs = true;
        self
    }

    /// It spends money, and says how much ([`Engine::spent`](crate::Engine::spent)).
    /// Its `with` may have `max-daily-usd`, which the engine keeps to and the
    /// step never sees: once the rule has cost that much on a day of this
    /// machine's clock, the step fails.
    #[must_use]
    pub fn spends(mut self) -> Self {
        self.spends = true;
        self
    }

    /// Doing it twice does no harm, so one cut off by a crash is started
    /// again. Any other is reported as "may have run".
    #[must_use]
    pub fn repeatable(mut self) -> Self {
        self.repeatable = true;
        self
    }
}
