//! What an expression may read at its place in a rule, checked when the
//! rule loads: a name that is wrong is an error then, never a condition that
//! is quietly false for ever.

use crate::problem::ProblemKind;

/// The fields of `rule`.
const RULE: [&str; 4] = ["name", "runs", "last_fired", "failures"];

/// The fields of a step in `steps`.
const STEP: [&str; 3] = ["outcome", "conclusion", "outputs"];

/// The data at one place.
#[derive(Debug, Clone, Default)]
pub(super) struct Scope<'a> {
    /// The fields `event` and `prev` can have, from the rule's triggers.
    pub(super) event: Vec<&'static str>,
    /// `item`, with `poll.each`.
    pub(super) item: bool,
    /// The names of the host's own data.
    pub(super) host: Vec<&'a str>,
    /// The steps before this one, None outside a step.
    pub(super) steps: Option<&'a [Before]>,
}

/// A step with an id, as a later one sees it.
#[derive(Debug, Clone)]
pub(super) struct Before {
    pub(super) id: String,
    /// Where it is among the rule's steps.
    pub(super) at: usize,
    pub(super) state: State,
}

/// Whether a step's result is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Ended,
    /// It runs in the background, and no `wait` for it came yet.
    Open,
    /// The same, and it was told to stop.
    Cancelled,
}

impl Scope<'_> {
    pub(super) fn names(&self) -> Vec<&str> {
        let mut names = vec!["event", "prev", "rule", "inputs", "now"];
        names.extend(self.item.then_some("item"));
        names.extend(self.steps.map(|_| "steps"));
        names.extend(&self.host);
        names
    }

    /// Whether `path`, a name and the fields after it, is there.
    pub(super) fn check(&self, path: &[String]) -> Result<(), ProblemKind> {
        let field = path.get(1).map(String::as_str);
        match (path[0].as_str(), field) {
            (name @ ("event" | "prev"), Some(field)) => has(name, field, &self.event),
            ("rule", Some(field)) => has("rule", field, &RULE),
            ("steps", field) => self.step(field, path.get(2).map(String::as_str)),
            _ => Ok(()),
        }
    }

    fn step(&self, id: Option<&str>, field: Option<&str>) -> Result<(), ProblemKind> {
        let id = id.ok_or(ProblemKind::WhichStep)?;
        let known = (self.steps.into_iter().flatten()).find(|s| s.id == id);
        match known.map(|s| s.state) {
            None => Err(ProblemKind::NoSuchStep { id: id.into() }),
            Some(State::Open | State::Cancelled) => {
                Err(ProblemKind::NotWaitedFor { id: id.into() })
            }
            Some(State::Ended) => field.map_or(Ok(()), |f| has(&format!("steps.{id}"), f, &STEP)),
        }
    }
}

fn has(name: &str, field: &str, known: &[&str]) -> Result<(), ProblemKind> {
    if known.contains(&field) {
        return Ok(());
    }
    Err(ProblemKind::UnknownField {
        name: name.to_string(),
        field: field.to_string(),
        known: known.iter().map(ToString::to_string).collect(),
    })
}
