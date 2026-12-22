//! What the engine asks of the program around it, and what it notes down.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::Saved;
use crate::{Rule, Script, Watch};

/// Something to do, in the order given. A [`Save`](Effect::Save) comes
/// before every start it covers: write it down first, and a crash loses no
/// run and repeats none.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Effect {
    /// Something happened, for the log. The same thing again and again (a
    /// poll that says what it said before) is recorded once:
    /// [`log`](super::Engine::log) has how often it came.
    Record(Entry),
    /// Keep this in the place of what was kept of the rule before.
    Save(Saved),
    /// Run this command and hand its answer to
    /// [`polled`](super::Engine::polled). Every one is owed an answer, a
    /// failure too, until an [`Unlisten`](Effect::Unlisten): the next poll
    /// waits for it.
    #[non_exhaustive]
    Poll {
        /// Who asks.
        source: SourceId,
        /// The command.
        command: Script,
    },
    /// Start this command, and hand its lines to
    /// [`heard`](super::Engine::heard) and its end to
    /// [`ended`](super::Engine::ended).
    #[non_exhaustive]
    Listen {
        /// Who asks.
        source: SourceId,
        /// The command.
        command: Script,
    },
    /// The same for a job that runs already.
    #[non_exhaustive]
    Follow {
        /// Who asks.
        source: SourceId,
        /// The job, by the program's own name for it.
        job: String,
    },
    /// Listen to something of this machine: hand a socket's lines to
    /// [`heard`](super::Engine::heard), files that changed to
    /// [`changed`](super::Engine::changed), and the end of it, a process's
    /// or a failure, to [`ended`](super::Engine::ended).
    #[non_exhaustive]
    Watch {
        /// Who asks.
        source: SourceId,
        /// What.
        watch: Watch,
    },
    /// Nobody listens to this source any more, or waits for its answer: stop
    /// its command.
    #[non_exhaustive]
    Unlisten {
        /// The source.
        source: SourceId,
    },
    /// Do this step: say when its work begins
    /// ([`step_began`](super::Engine::step_began)), and hand its end to
    /// [`step_ended`](super::Engine::step_ended).
    #[non_exhaustive]
    Start {
        /// The step.
        step: StepRef,
        /// What to do.
        work: Work,
        /// What it may read, as JSON: `event`, `steps`, `inputs`, `item`. A
        /// command gets it on its standard input.
        input: Value,
        /// The rules whose runs led here, this one last: what the step
        /// causes carries it along.
        chain: Vec<String>,
    },
    /// Stop this step; its end is still to be told.
    #[non_exhaustive]
    Cancel {
        /// The step.
        step: StepRef,
    },
    /// Tell the human.
    #[non_exhaustive]
    Tell {
        /// The rule it is about.
        rule: String,
        /// What there is to tell.
        notice: Notice,
    },
    /// The rule is over and gone: drop what was kept of it.
    #[non_exhaustive]
    Over {
        /// The rule, as it was.
        rule: Box<Rule>,
        /// Why.
        why: Over,
    },
}

/// One of a rule's sources, as it was when the engine asked for it. An
/// answer for one that is gone since is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceId {
    pub(super) rule: String,
    pub(super) trigger: usize,
    pub(super) token: u64,
}

impl SourceId {
    /// The rule it belongs to.
    pub fn rule(&self) -> &str {
        &self.rule
    }
}

/// One start of a step.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StepRef {
    pub(super) rule: String,
    pub(super) run: u64,
    pub(super) step: usize,
    pub(super) token: u64,
}

impl StepRef {
    /// The rule.
    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// The run, counted from 1 for each rule.
    pub fn run(&self) -> u64 {
        self.run
    }

    /// The step's place among the rule's steps, from 0.
    pub fn step(&self) -> usize {
        self.step
    }
}

/// What a step does, every `${{ }}` in it filled in.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Work {
    /// A command.
    #[non_exhaustive]
    Run {
        /// The command.
        script: Script,
        /// What to add to its environment.
        env: Vec<(String, String)>,
        /// What to add to it too: what these commands print, each a secret.
        /// It goes into no output, log or argument.
        secrets: Vec<(String, Script)>,
    },
    /// A step kind of the program's own.
    #[non_exhaustive]
    Uses {
        /// Its name.
        kind: String,
        /// Its `with`.
        with: Map<String, Value>,
    },
}

/// How a step ended.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct StepEnd {
    /// Whether it did what it should.
    pub ok: bool,
    /// What later steps read as `steps.<id>.outputs`.
    pub outputs: Map<String, Value>,
    /// What went wrong, for the log.
    pub error: Option<String>,
}

impl StepEnd {
    /// It went well.
    pub fn ok(outputs: Map<String, Value>) -> Self {
        Self {
            ok: true,
            outputs,
            error: None,
        }
    }

    /// It failed.
    pub fn failed(error: impl Into<String>, outputs: Map<String, Value>) -> Self {
        Self {
            ok: false,
            outputs,
            error: Some(error.into()),
        }
    }
}

/// What a polled command printed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Answer {
    /// Its exit code.
    pub exit_code: i32,
    /// What it printed.
    pub stdout: String,
    /// What it printed as errors.
    pub stderr: String,
}

impl Answer {
    /// An answer.
    pub fn new(exit_code: i32, stdout: impl Into<String>, stderr: impl Into<String>) -> Self {
        Self {
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }
}

/// One line of a rule's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Entry {
    /// When, in ms since the epoch.
    pub at: u64,
    /// The rule.
    pub rule: String,
    /// What happened.
    pub what: What,
}

/// What happened to a rule. Every event a rule hears gets one of these, so
/// "why did it not fire?" always has an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum What {
    /// A run began.
    #[non_exhaustive]
    Fired {
        /// The run, counted from 1.
        run: u64,
    },
    /// The event waits for a run of the same group to end.
    Queued,
    /// The event was added to one that waits already.
    Merged,
    /// A condition does not hold.
    #[non_exhaustive]
    NoMatch {
        /// Which, counted from 1.
        condition: usize,
    },
    /// The conditions hold, and have held since it last fired.
    StillTrue,
    /// The poll's answer is the one it gave last time.
    Unchanged,
    /// The poll's answer has no item that is new. (One the conditions refuse
    /// stays new, and is a [`NoMatch`](Self::NoMatch).)
    NothingNew,
    /// The first answer: its items count as seen.
    #[non_exhaustive]
    Learned {
        /// How many.
        items: usize,
    },
    /// The conditions hold, but not for long enough yet.
    Holding,
    /// It waits until no more events come.
    Settling,
    /// It fired too short a while ago.
    Cooldown,
    /// It fired as often as it may in an hour.
    Capped,
    /// As many events wait as may (100).
    Full,
    /// Its own run caused the event.
    Cycle,
    /// The rule is paused.
    Paused,
    /// Its `stop-after` came, and it only ends the runs it began.
    Stopped,
    /// A condition could not be read. That is never "false".
    #[non_exhaustive]
    ConditionFailed {
        /// Why.
        error: String,
    },
    /// A poll or a command failed.
    #[non_exhaustive]
    SourceFailed {
        /// Why.
        error: String,
    },
    /// A step ended.
    #[non_exhaustive]
    Step {
        /// The run.
        run: u64,
        /// The step's name.
        step: String,
        /// How it ended.
        outcome: Outcome,
        /// What went wrong.
        error: Option<String>,
    },
    /// A `uses: exit` step ended the run early.
    #[non_exhaustive]
    Left {
        /// The run.
        run: u64,
        /// How it says the run went.
        status: ExitStatus,
        /// Its `message`.
        message: Option<String>,
    },
    /// A run ended.
    #[non_exhaustive]
    Ran {
        /// The run.
        run: u64,
        /// How it ended.
        conclusion: Outcome,
    },
}

/// How a step or a run ended, in GitHub's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Outcome {
    /// It went well.
    Success,
    /// It failed.
    Failure,
    /// It was stopped.
    Cancelled,
    /// Its condition did not hold.
    Skipped,
}

impl Outcome {
    /// GitHub's word for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a `uses: exit` step says the run went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ExitStatus {
    /// As it should: there was nothing more to do.
    Success,
    /// Well enough, and the human is told.
    Warning,
    /// The run failed.
    Failure,
}

/// Something the human should know.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// Its conditions could not be read three times in a row, so it is
    /// paused.
    #[non_exhaustive]
    PausedOnErrors {
        /// The last error.
        error: String,
    },
    /// A poll or a command failed three times in a row. It is still tried.
    #[non_exhaustive]
    SourceFails {
        /// The last error.
        error: String,
    },
    /// A `uses: exit` step ended a run with a warning.
    #[non_exhaustive]
    Warned {
        /// Its `message`.
        message: Option<String>,
    },
    /// Three runs in a row failed.
    RunsFail,
    /// These steps were cut off by a crash. They may have run, so they are
    /// not started again.
    #[non_exhaustive]
    MayHaveRun {
        /// Their names.
        steps: Vec<String>,
    },
}

/// Why a rule is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Over {
    /// Its `stop-after` came.
    StopAfter,
    /// Nothing can wake it any more: its one time is past, its command ended.
    NothingLeft,
}
