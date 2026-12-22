//! What is wrong with a rule: everything at once, each with its place, so
//! one look at the answer is enough to fix the file.

use std::fmt;

use crate::{ConditionError, YamlError};

/// Why a text or a JSON value is no rule.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleError {
    /// The file does not read as YAML.
    Yaml(YamlError),
    /// It reads, and these things in it are wrong. Never empty.
    Problems(Vec<Problem>),
}

impl From<YamlError> for RuleError {
    fn from(error: YamlError) -> Self {
        Self::Yaml(error)
    }
}

/// One problem a line.
impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Yaml(error) => error.fmt(f),
            Self::Problems(problems) => {
                for (n, problem) in problems.iter().enumerate() {
                    if n > 0 {
                        f.write_str("\n")?;
                    }
                    problem.fmt(f)?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for RuleError {}

/// One thing wrong with a rule.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// The line it is on, from 1; None when the rule was no file.
    pub line: Option<usize>,
    /// Where it is, as `steps[0].with.text`; empty for the rule itself.
    pub place: String,
    /// What it is.
    pub kind: ProblemKind,
}

/// `line 3: steps[0].if: ...`.
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        if !self.place.is_empty() {
            write!(f, "{}: ", self.place)?;
        }
        self.kind.fmt(f)
    }
}

/// What can be wrong with a rule.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProblemKind {
    /// A key no rule has there.
    #[error("there is no key `{key}` here{}", meant(nearest.as_deref()))]
    #[non_exhaustive]
    UnknownKey {
        /// The key.
        key: String,
        /// The one most like it.
        nearest: Option<String>,
    },
    /// A key of GitHub's that has no place in a rule.
    #[error("a rule is one job on this machine: its `steps` sit at the top, there is no `{key}`")]
    #[non_exhaustive]
    NoJobs {
        /// The key.
        key: String,
    },
    /// A key that must be there is not.
    #[error("`{key}` is missing")]
    #[non_exhaustive]
    Missing {
        /// The key.
        key: String,
    },
    /// The value is of another kind than the key takes.
    #[error("this must be {what}")]
    #[non_exhaustive]
    Expected {
        /// What it takes, in words.
        what: String,
    },
    /// The text ends at a ` #`, where YAML starts a comment.
    #[error("everything after ` #` is a comment and would be lost: put quotes around the text")]
    CutByComment,
    /// Keys that do not go together.
    #[error("`{one}` and `{other}` do not go together")]
    #[non_exhaustive]
    Conflict {
        /// One of them.
        one: String,
        /// The other.
        other: String,
    },
    /// A condition or a `${{ }}` that cannot be used.
    #[error(transparent)]
    Condition(ConditionError),
    /// A `${{ }}` inside a longer text, or in a command.
    #[error(
        "`${{{{ }}}}` is a whole value of `env` or `with`, never part of a text or a command: name it under `env` and use `$NAME`"
    )]
    Interpolated,
    /// A `${{ }}` for an environment variable that says what runs.
    #[error("`{name}` says which program runs, so its value is written here: no `${{{{ }}}}`")]
    #[non_exhaustive]
    ChoosesWhatRuns {
        /// The variable.
        name: String,
    },
    /// A field that data does not have.
    #[error("`{name}` has no `{field}`; it has {}", listed(known))]
    #[non_exhaustive]
    UnknownField {
        /// The data's name.
        name: String,
        /// The field.
        field: String,
        /// The fields it has.
        known: Vec<String>,
    },
    /// A trigger this program does not hear.
    #[error("`{trigger}` is not heard here")]
    #[non_exhaustive]
    NotHeard {
        /// The trigger.
        trigger: String,
    },
    /// A `uses` this program does not know.
    #[error("there is no step `{kind}`{}; there is {}", meant(nearest.as_deref()), known.join(", "))]
    #[non_exhaustive]
    UnknownStepKind {
        /// The kind.
        kind: String,
        /// The one most like it.
        nearest: Option<String>,
        /// The ones there are.
        known: Vec<String>,
    },
    /// Two steps with one id.
    #[error("another step has the id `{id}`")]
    #[non_exhaustive]
    RepeatedId {
        /// The id.
        id: String,
    },
    /// A name that is no step's before this one.
    #[error("no step before this one has the id `{id}`")]
    #[non_exhaustive]
    NoSuchStep {
        /// The id.
        id: String,
    },
    /// `steps` read in a way that hides which step is meant.
    #[error("write `steps.<id>`, so it can be checked which step is meant")]
    WhichStep,
    /// The result of a background step, read before a `wait` for it.
    #[error("`{id}` may still be running here: put `wait: {id}` before this")]
    #[non_exhaustive]
    NotWaitedFor {
        /// The step's id.
        id: String,
    },
    /// A `wait` or `cancel` for a step that does not run in the background.
    #[error("`{id}` does not run in the background")]
    #[non_exhaustive]
    NotInBackground {
        /// The step's id.
        id: String,
    },
    /// A step that ends the job is not the last thing the job does.
    #[error("`{kind}` ends the job, so it must be the last step, with nothing still running")]
    #[non_exhaustive]
    EndsTheJob {
        /// The step's kind.
        kind: String,
    },
}

fn listed(known: &[String]) -> String {
    if known.is_empty() {
        return "nothing here".into();
    }
    known.join(", ")
}

fn meant(nearest: Option<&str>) -> String {
    nearest.map_or_else(String::new, |n| format!(" (did you mean `{n}`?)"))
}

/// The one of `known` that is `given` with a few typing errors in it.
pub(crate) fn nearest<'a>(given: &str, known: impl Iterator<Item = &'a str>) -> Option<String> {
    let most = given.chars().count() / 3 + 1;
    (known.map(|k| (distance(given, k), k)))
        .filter(|(far, _)| *far <= most)
        .min()
        .map(|(_, k)| k.to_string())
}

/// How many letters to change, add or drop to get from `a` to `b`.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.chars().count()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.chars().enumerate() {
            let changed = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[row.len() - 1]
}
