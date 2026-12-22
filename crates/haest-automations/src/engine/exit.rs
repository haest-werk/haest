//! `uses: exit`: a step that ends the run, well or not, because of what the
//! run found out.

use serde_json::{Map, Value};

use super::{Engine, ExitStatus, Notice, Outcome, What, state::StepState};
use crate::rule::{Action, Step};

/// The kind of step it is.
pub(super) const EXIT: &str = "exit";

/// What the step says when it does not name a `status`.
const SAYS_NOTHING: ExitStatus = ExitStatus::Success;

impl ExitStatus {
    pub(crate) const WORDS: &str = "success, warning or failure";

    /// The one with this name.
    pub(crate) fn named(word: &Value) -> Option<Self> {
        match word.as_str()? {
            "success" => Some(Self::Success),
            "warning" => Some(Self::Warning),
            "failure" => Some(Self::Failure),
            _ => None,
        }
    }
}

impl Step {
    /// Whether it ended its run, as it stands: a run that goes on after it
    /// has been left too.
    pub(super) fn left(&self, state: &StepState) -> bool {
        matches!(&self.action, Action::Uses { kind, .. } if kind == EXIT)
            && matches!(state, StepState::Ended { outcome, .. } if *outcome != Outcome::Skipped)
    }
}

impl Engine {
    /// The step at `at` ends its run. What runs beside it is told to stop,
    /// and of the steps after it only those run that ask how the job stands.
    pub(super) fn exit(
        &mut self,
        now: u64,
        name: &str,
        id: u64,
        at: usize,
        with: &Map<String, Value>,
    ) {
        let status = with
            .get("status")
            .map_or(Some(SAYS_NOTHING), ExitStatus::named);
        let Some(status) = status else {
            let error = format!("its `status` is not {}", ExitStatus::WORDS);
            return self.end_step(now, name, id, at, Outcome::Failure, Map::new(), Some(error));
        };
        let message = with.get("message").map(|message| match message {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        let armed = self.rules.get_mut(name).expect("its run goes on");
        let run = armed.run_mut(id).expect("it goes on");
        let failed = status == ExitStatus::Failure;
        run.left = true;
        run.failed |= failed;
        let outcome = if failed {
            Outcome::Failure
        } else {
            Outcome::Success
        };
        run.end(at, outcome, Map::new());
        run.stop_steps(name, &mut self.out);
        armed.dirty = true;
        if status == ExitStatus::Warning {
            let message = message.clone();
            self.out.tell(name, Notice::Warned { message });
        }
        let what = What::Left {
            run: id,
            status,
            message,
        };
        armed.note(now, &mut self.out, what);
    }
}
