//! `haest automations`: rules that outlive a conversation (PLAN D113).
//!
//! A permanent rule is a file of the human's, `<config_dir>/automations/
//! <name>.yml`. What runs is never that file but the copy its approval made
//! (rules.rs): an edit asks again, and until then the approved version goes
//! on. One process runs them all, the supervisor (`haest automations
//! serve`, supervisor.rs), which has no model, no key and no conversation;
//! `install` has the system start it at login (install.rs). The commands
//! here read the files themselves and ask the supervisor on its socket
//! (link.rs) for what only it knows. What its steps can do is in
//! program.rs: commands, a word to the human (notify.rs), and a haest
//! session, started when a rule needs one (session.rs).

mod approve;
mod commands;
mod install;
mod link;
mod notify;
mod program;
mod rules;
#[cfg(feature = "daemon")]
mod session;
mod supervisor;

use std::{path::PathBuf, process::ExitCode};

use clap::Subcommand;
use haest::config::Loaded;

use self::rules::Places;
use crate::{render::inert, say::errln};

/// `haest automations`.
#[derive(Debug, Subcommand)]
pub(crate) enum AutomationsAction {
    /// Read a rule and say everything that is wrong with it, by line; print it as haest reads it when nothing is. Nothing in it runs.
    Check {
        /// The rule, a YAML file.
        file: PathBuf,
    },
    /// List the permanent rules, where each stands, and the ones this repository brings along.
    List {
        /// One JSON array.
        #[arg(long)]
        json: bool,
    },
    /// Show a rule, where it stands and the last of its log.
    Show {
        /// Its name.
        name: String,
        /// As JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show everything a rule heard, and why it did or did not fire.
    Log {
        /// Its name.
        name: String,
        /// One JSON line per entry.
        #[arg(long)]
        json: bool,
    },
    /// Try a rule: its polls run once and the files it would watch are counted. No step runs.
    Test {
        /// Its name, or a YAML file.
        rule: String,
    },
    /// Read a rule, then let it run from now on, without asking again until its file changes. Asks at the terminal. A file from elsewhere is copied into your rules.
    Approve {
        /// Its name, or a YAML file.
        rule: String,
    },
    /// Take an approval back: the rule stops, and its file stays.
    Revoke {
        /// Its name.
        name: String,
    },
    /// Run a rule now (one with `workflow_dispatch`).
    Run {
        /// Its name.
        name: String,
        /// Its inputs, `name=value`.
        inputs: Vec<String>,
    },
    /// Do a rule's last run again, when it did not go well: from the step that failed.
    Rerun {
        /// Its name.
        name: String,
        /// Every step again.
        #[arg(long)]
        all: bool,
    },
    /// Stop a rule's runs. The rule goes on.
    Cancel {
        /// Its name.
        name: String,
    },
    /// Let a rule hear nothing until `resume`.
    Pause {
        /// Its name.
        name: String,
    },
    /// Go on with a paused rule.
    Resume {
        /// Its name.
        name: String,
    },
    /// Send the rules an event: those `on: repository_dispatch` with this type hear it.
    Dispatch {
        /// Its type.
        kind: String,
        /// Its `client_payload`, as JSON.
        payload: Option<String>,
    },
    /// Run the approved rules, until stopped. `install` does this at every login.
    Serve,
    /// Have the system run the approved rules from now on: at every login, and again after a crash.
    Install,
    /// Undo `install`. The rules and their approvals stay.
    Uninstall,
}

/// How a command ended: what went wrong, for the human.
type Done = Result<(), String>;

pub(crate) async fn run(action: AutomationsAction, loaded: &Loaded) -> ExitCode {
    let done = match Places::of(loaded) {
        Err(why) => Err(why),
        Ok(at) => act(action, at).await,
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            why.lines().for_each(|l| errln!("{}", inert(l)));
            ExitCode::FAILURE
        }
    }
}

async fn act(action: AutomationsAction, at: Places) -> Done {
    use AutomationsAction as A;
    match action {
        A::Check { file } => commands::check(&at, &file),
        A::List { json } => commands::list(&at, json),
        A::Show { name, json } => commands::show(&at, &name, json),
        A::Log { name, json } => commands::log(&at, &name, json),
        A::Test { rule } => commands::test(&at, &rule).await,
        A::Approve { rule } => approve::approve(&at, &rule).await,
        A::Revoke { name } => approve::revoke(&at, &name),
        A::Run { name, inputs } => commands::run(&at, name, &inputs),
        A::Rerun { name, all } => {
            let said = format!("{name} does its last run again.");
            commands::tell(&at, &link::Ask::Rerun { name, all }, &said)
        }
        A::Cancel { name } => {
            let said = format!("{name}'s runs are stopped.");
            commands::tell(&at, &link::Ask::Cancel { name }, &said)
        }
        A::Pause { name } => {
            let said = format!("{name} is paused: haest automations resume {name} goes on.");
            commands::tell(&at, &link::Ask::Pause { name }, &said)
        }
        A::Resume { name } => {
            let said = format!("{name} goes on.");
            commands::tell(&at, &link::Ask::Resume { name }, &said)
        }
        A::Dispatch { kind, payload } => commands::dispatch(&at, kind, payload.as_deref()),
        A::Serve => supervisor::serve(at).await,
        A::Install => install::install(&at),
        A::Uninstall => install::uninstall(&at),
    }
}
