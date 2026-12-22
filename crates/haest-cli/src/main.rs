//! `haest`: the command line agent, a terminal over `haest::runtime`.
//!
//! ```text
//!   haest                     a conversation in this directory
//!   haest "fix the test"      the same, starting with that
//!   haest -p "..." / cmd | haest -p   answer once, print the answer, exit
//!   haest --json -p "..."     every loop event as one JSON line
//!   haest --stdio             driven by the parent process: requests on stdin, frames on stdout
//!   haest -r [id]             continue a session (the latest here without an id)
//!   haest --bg "..."          the conversation in the background: prints the id
//!   haest attach [id]         a background session in this terminal (Ctrl+D detaches)
//!   haest models | sessions   what haest knows / what it has saved
//!   haest settings            every setting, its value and where it came from
//!   haest ctl list | events <id> --follow | send <id> "..."   another haest here, by its control socket
//!   haest acp                 an editor's agent (Zed, JetBrains, any ACP client) over stdin and stdout
//! ```
//!
//! Unix only (macOS, Linux): the terminal, the workspace's process groups
//! and the control socket are Unix's.

#[cfg(not(unix))]
compile_error!(
    "haest-cli runs on Unix only (macOS, Linux): its terminal, process groups and control socket"
);

mod acp;
mod agents;
mod anvil;
mod args;
mod ask;
#[cfg(feature = "daemon")]
mod attach;
mod automations;
mod broker;
mod control;
mod conversation;
mod ctl;
#[cfg(feature = "daemon")]
mod daemon;
mod failed;
mod front;
mod highlight;
mod history;
mod job;
mod markdown;
mod models;
mod modes;
mod mods;
mod palette;
mod place;
mod print;
mod prompt;
mod remedy;
mod render;
mod repl;
mod run;
mod say;
mod session;
mod show;
mod signals;
mod stdio;
mod term;
mod tui;
mod waits;

use std::{collections::HashMap, ffi::OsString, path::PathBuf, process::ExitCode};

use haest::{
    config::{Loaded, Loader, env_var},
    core::session::sessions_dir,
    runtime::list_sessions,
    settings::Settings,
    workspace::RealFs,
};

use crate::{
    args::{Args, Command},
    failed::load_failed,
    say::{errln, outln},
};

/// The CLI's own error line on stderr, and `code`.
fn fail(code: u8, msg: impl std::fmt::Display) -> ExitCode {
    let msg = msg.to_string();
    errln!("haest: {}", render::inert(&msg));
    ExitCode::from(code)
}

async fn subcommand(cmd: Command, loaded: &Loaded) -> ExitCode {
    let s = &loaded.config.settings;
    match cmd {
        Command::Automations(action) => return automations::run(action, loaded).await,
        Command::Models { action } => return models::exit(models::run(action, loaded).await),
        Command::Sessions { here } => {
            let dir = sessions_dir(&s.data_dir);
            let rows: Vec<String> = list_sessions(&RealFs, &dir)
                .await
                .iter()
                .filter(|info| !here || info.cwd == s.cwd)
                .map(|info| session::format_row(info, !here))
                .collect();
            if rows.is_empty() {
                errln!("No saved sessions{}.", if here { " here" } else { "" });
            }
            rows.iter().for_each(|r| outln!("{r}"));
        }
        Command::Settings => show::settings_report(loaded)
            .iter()
            .for_each(|l| outln!("{}", render::inert(l))),
        Command::Ctl(cmd) => return ctl::run(cmd, &loaded.config).await,
        #[cfg(feature = "daemon")]
        Command::Attach { id } => return attach::run(id.as_deref(), loaded).await,
        // Served before the load (main): each session loads its own directory's.
        Command::Acp => unreachable!("haest acp is served before the load"),
    }
    ExitCode::SUCCESS
}

/// A stream id as the terminal shows it: its first 8 characters, which
/// every command that takes an id reads as a prefix.
pub(crate) fn short(sid: &str) -> &str {
    sid.get(..8).unwrap_or(sid)
}

/// The environment's variables whose name and value are both Unicode; any
/// other is skipped (`std::env::vars` would panic on it).
fn unicode_vars(vars: impl Iterator<Item = (OsString, OsString)>) -> HashMap<String, String> {
    vars.filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

/// The working directory: `-C`, else the process's; real and a directory.
fn working_dir(args: &Args) -> Result<PathBuf, String> {
    let dir = match &args.cwd {
        Some(d) => d.clone(),
        None => std::env::current_dir()
            .map_err(|e| format!("cannot read the current directory: {e}"))?,
    };
    match std::fs::canonicalize(&dir) {
        Ok(real) if real.is_dir() => Ok(real),
        _ => Err(format!("{} is not a directory", dir.display())),
    }
}

fn main() -> ExitCode {
    // A durable job's wrapper (`haest --job-wrapper`), before the command
    // line is parsed or anything else starts: it lives as long as its job.
    if let Some(args) = job::wrapper_args(std::env::args_os()) {
        return job::run(args);
    }
    run()
}

#[tokio::main]
async fn run() -> ExitCode {
    // Dropped last: whatever ends the run, the tools and MCP servers it
    // runs end too.
    let _children = signals::ChildrenEnd;
    let mut cli = match args::parse_from(std::env::args_os()) {
        Ok(c) => c,
        Err(e) => e.exit(),
    };
    let command = cli.args.command.take();
    let env = unicode_vars(std::env::vars_os());
    let cwd = match working_dir(&cli.args) {
        Ok(d) => d,
        Err(e) => return fail(2, e),
    };
    let home = env_var(&env, "HOME").unwrap_or("/").to_string();
    if let Some(Command::Acp) = command {
        return acp::serve(env, cli.settings, cwd, home).await;
    }
    let defaults = Settings::bare(cwd, home);
    // `haest models update` rewrites the downloaded catalog: a broken one
    // must not stop it, so it loads without installing it.
    let updating = matches!(
        &command,
        Some(Command::Models {
            action: Some(models::ModelsAction::Update { .. })
        })
    );
    let loaded = match Loader::standard(defaults, env, cli.settings.clone())
        .with_downloaded_catalog(!updating)
        .load(&RealFs)
        .await
    {
        Ok(l) => l,
        Err(e) => return fail(2, load_failed(e)),
    };
    match command {
        Some(cmd) => {
            if matches!(cmd, Command::Ctl(_)) {
                lines_note(&cli, &loaded, "haest ctl");
            }
            subcommand(cmd, &loaded).await
        }
        None => conversation::run(&cli, loaded).await,
    }
}

/// A run that always draws lines (`run`), asked for the TUI's pane with
/// `--ui tui`: it says why it draws lines.
fn lines_note(cli: &args::Cli, loaded: &Loaded, run: &str) {
    if let tui::Drawing::Lines(Some(note)) =
        tui::choose(loaded.config.ui, cli.given("ui"), Some(run), Ok(()))
    {
        errln!("haest: {}", render::inert(&note));
    }
}
