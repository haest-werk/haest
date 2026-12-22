//! `haest automations check`: a rule's file read as haest reads it, before
//! anything runs it.

use std::{path::PathBuf, process::ExitCode};

use clap::Subcommand;
use haest::runtime::check_automation;

use crate::{
    render::inert,
    say::{errln, outln},
};

/// `haest automations`.
#[derive(Debug, Subcommand)]
pub(crate) enum AutomationsAction {
    /// Read a rule and say everything that is wrong with it, by line; print it as haest reads it when nothing is. Nothing in it runs.
    Check {
        /// The rule, a YAML file.
        file: PathBuf,
    },
}

/// The rule on stdout, or its mistakes on stderr and exit 1.
pub(crate) fn run(action: &AutomationsAction) -> ExitCode {
    let AutomationsAction::Check { file } = action;
    let read = std::fs::read_to_string(file).map_err(Into::into);
    match read.and_then(|text| check_automation(&text)) {
        Ok(rule) => {
            rule.lines().for_each(|l| outln!("{}", inert(l)));
            ExitCode::SUCCESS
        }
        Err(why) => {
            let why = format!("{}: {why}", file.display());
            why.lines().for_each(|l| errln!("{}", inert(l)));
            ExitCode::FAILURE
        }
    }
}
