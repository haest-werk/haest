//! The conditions of a rule (`if:`, and the value in a `${{ }}`): CEL
//! expressions over the event's data, checked when the rule is read.

mod check;

use std::{fmt, sync::Arc, sync::LazyLock, time::Duration};

use cel::{Context, Deadline, Env, ExecutionError, Program, RuntimeOptions};
use serde_json::{Map, Value};

/// The longest a condition may be, in bytes. What it can build without a
/// loop is bounded by its own length.
const MAX_BYTES: usize = 4 * 1024;

/// The stack the CEL parser runs on. It stops at 96 levels, and in a debug
/// build takes some 150 KB for each: 13 brackets overflow a tokio worker's
/// 2 MiB (measured).
const PARSER_STACK: usize = 32 * 1024 * 1024;

/// The most rounds its `exists`, `all` and `filter` may make together.
const MAX_ROUNDS: u64 = 10_000;

/// The longest one evaluation may take: a slow regex is stopped here.
const MAX_TIME: Duration = Duration::from_millis(50);

/// CEL's standard functions, with the caps above.
static ENV: LazyLock<Arc<Env>> = LazyLock::new(|| {
    let mut env = Env::stdlib();
    env.set_options(RuntimeOptions::default().with_max_iterations(MAX_ROUNDS));
    Arc::new(env)
});

/// How a job stands when a step's condition is read: what `success()`,
/// `failure()` and `cancelled()` answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobStatus {
    /// Every step so far went well, or may fail.
    #[default]
    Success,
    /// A step failed.
    Failure,
    /// The run was cancelled.
    Cancelled,
}

/// A CEL expression, ready to be asked: every name and function in it is
/// known, and it cannot run long or build more data than it was given.
///
/// # Examples
///
/// ```
/// use haest_automations::{Condition, ConditionError, JobStatus};
/// use serde_json::json;
///
/// # fn main() -> Result<(), ConditionError> {
/// let red = Condition::compile("event.checks.exists(c, c == 'fail')", &["event"])?;
/// let data = json!({ "event": { "checks": ["pass", "fail"] } });
/// assert!(red.holds(data.as_object().unwrap(), JobStatus::Success)?);
///
/// // A name that is not there is an error now, not a rule that never fires.
/// assert!(Condition::compile("evnt.ok", &["event"]).is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Condition {
    text: String,
    program: Arc<Program>,
}

/// What it says.
impl fmt::Debug for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Condition").field(&self.text).finish()
    }
}

/// Two conditions that say the same are the same.
impl PartialEq for Condition {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for Condition {}

impl Condition {
    /// `text` read as an expression over the data named `names`.
    ///
    /// # Errors
    ///
    /// It does not parse, asks for a name or a function that is not there,
    /// or could build more data than it is given.
    pub fn compile(text: &str, names: &[&str]) -> Result<Self, ConditionError> {
        let program = parse(text)?;
        check::check(&program.expression().expr, names, &ENV)?;
        Ok(Self {
            text: text.to_string(),
            program: Arc::new(program),
        })
    }

    /// The expression as written.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether it holds over `data`, which has the names it was compiled
    /// with, in a job that stands at `status`.
    ///
    /// # Errors
    ///
    /// It failed (a field that is not there, two types that do not compare),
    /// took too long, or its answer is no true or false. None of these is
    /// "false": a caller tells them apart, or a typo is a rule that never
    /// fires.
    pub fn holds(
        &self,
        data: &Map<String, Value>,
        status: JobStatus,
    ) -> Result<bool, ConditionError> {
        match self.run(data, status)? {
            cel::Value::Bool(holds) => Ok(holds),
            other => Err(ConditionError::NotABool {
                got: other.type_of().to_string(),
            }),
        }
    }

    /// Its value over `data`, as JSON: what a `${{ }}` stands for.
    ///
    /// # Errors
    ///
    /// It failed, took too long, or its value has no JSON form.
    pub fn value(
        &self,
        data: &Map<String, Value>,
        status: JobStatus,
    ) -> Result<Value, ConditionError> {
        (self.run(data, status)?.json()).map_err(|e| ConditionError::Failed {
            what: e.to_string(),
        })
    }

    /// The names it reads and the fields after each, as written:
    /// `steps.test.outcome` is `["steps", "test", "outcome"]`.
    pub(crate) fn paths(&self) -> Vec<Vec<String>> {
        check::paths(&self.program.expression().expr)
    }

    /// Whether it asks how the job stands. One that does not is read as
    /// `success() && ...`, as GitHub does.
    pub(crate) fn asks_status(&self) -> bool {
        check::asks_status(&self.program.expression().expr)
    }

    fn run(
        &self,
        data: &Map<String, Value>,
        status: JobStatus,
    ) -> Result<cel::Value, ConditionError> {
        let failed = |what: String| ConditionError::Failed { what };
        let deadline = Deadline::after(MAX_TIME);
        let mut context = Context::with_env(ENV.clone());
        for (name, value) in data {
            (context.add_variable(name.as_str(), value)).map_err(|e| failed(e.to_string()))?;
        }
        for (name, answer) in [
            ("success", status == JobStatus::Success),
            ("failure", status == JobStatus::Failure),
            ("cancelled", status == JobStatus::Cancelled),
            ("always", true),
        ] {
            (context.add_function(name, move || answer)).map_err(|e| failed(e.to_string()))?;
        }
        context.set_interrupt(&deadline);
        self.program.execute(&context).map_err(|e| match e {
            ExecutionError::Interrupted | ExecutionError::IterationBudgetExceeded { .. } => {
                ConditionError::TooSlow
            }
            other => failed(other.to_string()),
        })
    }
}

/// `text` parsed, on a stack of its own ([`PARSER_STACK`]).
fn parse(text: &str) -> Result<Program, ConditionError> {
    if text.len() > MAX_BYTES {
        return Err(ConditionError::TooLong);
    }
    let syntax = |what: String| ConditionError::Syntax { what };
    let compile = || {
        ENV.compile(text).map_err(|e| {
            syntax((e.errors.first()).map_or_else(|| e.to_string(), |first| first.msg.clone()))
        })
    };
    std::thread::scope(|scope| {
        let parser = std::thread::Builder::new().stack_size(PARSER_STACK);
        let parser = (parser.spawn_scoped(scope, compile))
            .map_err(|e| syntax(format!("no thread to parse it on: {e}")))?;
        (parser.join()).unwrap_or_else(|_| Err(syntax("the parser failed on it".into())))
    })
}

/// Why a condition cannot be used, or gave no answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConditionError {
    /// It is no CEL expression.
    #[error("it does not parse: {what}")]
    Syntax {
        /// The parser's words.
        what: String,
    },
    /// A name that is not there.
    #[error("there is no `{name}` here; there is {}", known.join(", "))]
    UnknownName {
        /// The name.
        name: String,
        /// The names there are.
        known: Vec<String>,
    },
    /// A function that is not there.
    #[error("there is no function `{name}`")]
    UnknownFunction {
        /// The function.
        name: String,
    },
    /// A function GitHub writes `contains(a, b)` and CEL `a.contains(b)`.
    #[error("write `a.{name}(b)`, not `{name}(a, b)`")]
    WriteAsMethod {
        /// The function.
        name: String,
    },
    /// A loop that could build more data than it was given: over a value
    /// the expression makes itself, or a `map`.
    #[error(
        "`exists`, `all` and `filter` go over the event's own data here, and there is no `map`"
    )]
    BuildsData,
    /// Longer than any condition needs.
    #[error("it is longer than {} KB", MAX_BYTES / 1024)]
    TooLong,
    /// It nests deeper than any condition needs.
    #[error("it nests too deep; split it into a list of conditions")]
    TooDeep,
    /// It ran past its time or its rounds.
    #[error("it took too long")]
    TooSlow,
    /// It failed on this data.
    #[error("{what}")]
    Failed {
        /// Why.
        what: String,
    },
    /// Its answer is neither true nor false.
    #[error("it must be true or false; it is a value of type {got}")]
    NotABool {
        /// The type of its answer.
        got: String,
    },
}

#[cfg(test)]
mod tests;
