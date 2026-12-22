//! What a rule listens to, as the engine takes it.

use std::{path::PathBuf, time::Duration};

use serde_json::Value;

use super::watch::FileTrigger;
use crate::{Cron, Zone, condition::Condition};

/// What wakes a rule, by its name under `on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TriggerKind {
    /// `schedule`: a cron expression, an interval or one point in time.
    Schedule,
    /// `poll`: a command run again and again, for what it prints.
    Poll,
    /// `command`: a command that keeps running, for each line it prints.
    Command,
    /// `job`: one that the program runs already.
    Job,
    /// `file`: files that come, change or go.
    File,
    /// `process`: the end of any process of this machine.
    Process,
    /// `socket`: a Unix socket, for each line another program writes to it.
    Socket,
    /// `repository_dispatch`: what another program or rule sent.
    RepositoryDispatch,
    /// `workflow_dispatch`: a run by hand.
    WorkflowDispatch,
    /// `workflow_run`: another rule's run.
    WorkflowRun,
    /// `quiet`: nothing came from the rule's other triggers for this long.
    Quiet,
}

impl TriggerKind {
    pub(crate) const ALL: [Self; 11] = [
        Self::Schedule,
        Self::Poll,
        Self::Command,
        Self::Job,
        Self::File,
        Self::Process,
        Self::Socket,
        Self::RepositoryDispatch,
        Self::WorkflowDispatch,
        Self::WorkflowRun,
        Self::Quiet,
    ];

    /// Its name under `on`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Poll => "poll",
            Self::Command => "command",
            Self::Job => "job",
            Self::File => "file",
            Self::Process => "process",
            Self::Socket => "socket",
            Self::RepositoryDispatch => "repository_dispatch",
            Self::WorkflowDispatch => "workflow_dispatch",
            Self::WorkflowRun => "workflow_run",
            Self::Quiet => "quiet",
        }
    }

    /// The fields its events have, besides those of [`EVERY_EVENT`].
    pub(crate) fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Schedule => &["scheduled", "missed"],
            Self::Poll => &["exit_code", "text", "json", "changed"],
            Self::Command | Self::Job => &["type", "line", "json", "exit_code"],
            Self::File => &["type", "path", "paths", "files"],
            Self::Process => &["pid"],
            Self::Socket => &["type", "line", "json"],
            Self::RepositoryDispatch => &["type", "client_payload"],
            Self::WorkflowDispatch => &["inputs"],
            Self::WorkflowRun => &["type", "workflow", "conclusion"],
            Self::Quiet => &["seconds"],
        }
    }
}

/// The fields of a poll's answer that an item's event leaves out once its
/// conditions were asked: a hundred items would carry the whole answer each.
pub(crate) const ANSWER: [&str; 2] = ["text", "json"];

/// The fields every event has: its trigger's name, when it came, how many
/// it stands for when several were made one, and those others.
pub(crate) const EVERY_EVENT: [&str; 4] = ["trigger", "at", "count", "earlier"];

/// One thing a rule listens to.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Trigger {
    Schedule(Schedule),
    Poll(Box<Poll>),
    Command { command: Script, heard: Heard },
    Job { id: String, heard: Heard },
    File(Box<FileTrigger>),
    Process { pid: u32 },
    Socket { path: PathBuf },
    RepositoryDispatch { types: Vec<String> },
    WorkflowDispatch { inputs: Vec<Input> },
    WorkflowRun { rules: Vec<String>, types: RunTypes },
    Quiet { after: Duration },
    Own(OwnTrigger),
}

/// An event of the program's own ([`EventKind`](crate::EventKind)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnTrigger {
    pub(crate) name: String,
    /// None: every type.
    pub(crate) types: Vec<String>,
    /// All it may say.
    pub(crate) fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Schedule {
    Cron(Cron, Zone),
    Every(Duration),
    /// Once, in ms since the epoch.
    At(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Poll {
    pub(crate) command: Script,
    pub(crate) every: Duration,
    pub(crate) fire: Fire,
    /// How long the conditions must hold first (`for`).
    pub(crate) hold: Duration,
    pub(crate) each: Option<Each>,
}

/// One event for each item of an answer, once.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Each {
    pub(crate) list: Condition,
    pub(crate) name: Condition,
    /// Whether what the first answer holds already is new.
    pub(crate) initial: bool,
}

/// When a poll whose conditions hold fires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fire {
    /// When they start to hold.
    Rise,
    /// When the answer is another one than last time.
    Change,
    Every,
}

/// What of a running command is an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Heard {
    pub(crate) lines: bool,
    pub(crate) end: bool,
}

/// Which moments of another rule's run are events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunTypes {
    pub(crate) requested: bool,
    pub(crate) completed: bool,
}

/// A value given to a run by hand.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Input {
    pub(crate) name: String,
    pub(crate) required: bool,
    pub(crate) default: Option<serde_json::Value>,
    pub(crate) kind: InputKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputKind {
    Text,
    Yes,
    Number,
    Choice(Vec<String>),
}

/// A command, and how and where it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Script {
    /// The command.
    pub run: String,
    /// The shell to run it in, when the rule names one: a program's name or
    /// path, which takes the command after `-c`.
    pub shell: Option<String>,
    /// The directory to run it in, when the rule names one.
    pub working_directory: Option<String>,
}

/// A command to run.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Command {
    /// The command, its shell and its directory.
    pub script: Script,
    /// What to add to its environment.
    pub env: Vec<(String, String)>,
    /// Its environment is [`env`](Self::env) and nothing else: it does not
    /// see this process's. No rule sets it, a program may.
    pub env_clear: bool,
    /// What to write to its standard input, as one line of JSON; nothing
    /// when `None`.
    pub input: Option<Value>,
}

impl Command {
    /// One with nothing added to its environment, and no input.
    pub fn new(script: Script) -> Self {
        Self {
            script,
            ..Self::default()
        }
    }
}

/// `on` as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct On {
    pub(crate) triggers: Vec<Trigger>,
    pub(crate) cooldown: Duration,
    /// How long nothing more must come before a run starts, and the longest
    /// that may put it off.
    pub(crate) settle: Option<(Duration, Duration)>,
    pub(crate) stop: Option<Stop>,
}

/// When a rule is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    After(Duration),
    At(u64),
}

impl Trigger {
    /// It is listened to for as long as the rule is armed, by something that
    /// must run for it.
    pub(crate) fn listens(&self) -> bool {
        match self {
            Self::Poll(_)
            | Self::Command { .. }
            | Self::Job { .. }
            | Self::File(_)
            | Self::Process { .. }
            | Self::Socket { .. } => true,
            Self::Schedule(_)
            | Self::RepositoryDispatch { .. }
            | Self::WorkflowDispatch { .. }
            | Self::WorkflowRun { .. }
            | Self::Quiet { .. }
            | Self::Own(_) => false,
        }
    }

    /// Its name under `on`.
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Own(own) => &own.name,
            _ => self.kind().map_or("", TriggerKind::name),
        }
    }

    /// The fields its events have, besides those of [`EVERY_EVENT`].
    pub(crate) fn fields(&self) -> Vec<&str> {
        match self {
            Self::Own(own) => (own.fields.iter().map(String::as_str))
                .chain(["type"])
                .collect(),
            _ => self.kind().map_or(&[][..], TriggerKind::fields).to_vec(),
        }
    }

    /// None for one of the program's own.
    fn kind(&self) -> Option<TriggerKind> {
        Some(match self {
            Self::Schedule(_) => TriggerKind::Schedule,
            Self::Poll(_) => TriggerKind::Poll,
            Self::Command { .. } => TriggerKind::Command,
            Self::Job { .. } => TriggerKind::Job,
            Self::File(_) => TriggerKind::File,
            Self::Process { .. } => TriggerKind::Process,
            Self::Socket { .. } => TriggerKind::Socket,
            Self::RepositoryDispatch { .. } => TriggerKind::RepositoryDispatch,
            Self::WorkflowDispatch { .. } => TriggerKind::WorkflowDispatch,
            Self::WorkflowRun { .. } => TriggerKind::WorkflowRun,
            Self::Quiet { .. } => TriggerKind::Quiet,
            Self::Own(_) => return None,
        })
    }
}

impl InputKind {
    /// `text` as a value of this kind.
    pub(crate) fn read(&self, text: &str) -> Option<serde_json::Value> {
        match self {
            Self::Text => Some(text.into()),
            Self::Yes => text.parse::<bool>().ok().map(Into::into),
            Self::Number => (text.parse::<serde_json::Number>().ok()).map(Into::into),
            Self::Choice(options) => options.iter().any(|o| o == text).then(|| text.into()),
        }
    }
}
