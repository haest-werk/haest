//! `haest`: the command line agent, a terminal over `haest::runtime`.
//!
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
//!
//! Unix only (macOS, Linux): the terminal, the workspace's process groups
//! and the control socket are Unix's.

#[cfg(not(unix))]
compile_error!(
    "haest-cli runs on Unix only (macOS, Linux): its terminal, process groups and control socket"
);

mod acp;
mod agents;
mod args;
mod ask;
#[cfg(feature = "daemon")]
mod attach;
mod broker;
mod ctl;
#[cfg(feature = "daemon")]
mod daemon;
mod failed;
mod models;
mod mods;
mod print;
mod prompt;
mod remedy;
mod render;
mod repl;
mod run;
mod session;
mod show;
mod stdio;
mod term;
mod waits;

use std::{
    collections::HashMap, ffi::OsString, io::IsTerminal, path::PathBuf, process::ExitCode,
    sync::Arc,
};

use haest::{
    config::{ControlSocket, Loaded, Loader, env_var},
    core::{error::report, session::sessions_dir},
    runtime::{Sandbox, Ui, list_sessions},
    session::{Hub, HubOptions, SessionPrompter, start},
    settings::Settings,
    transport::{Attached, Grant, UnixSocket},
    wire::Origin,
    workspace::RealFs,
};

use crate::{
    args::{Args, Command},
    broker::BrokerLink,
    failed::{build_failed, load_failed},
    mods::{CliPrompter, TermPrompter},
    print::{print_input, print_mode},
    run::{Brakes, Session},
    stdio::{stdio_lost, stdio_mode},
    term::{Runtime, TermUi},
};

#[expect(clippy::print_stderr, reason = "the CLI's own error line")]
fn fail(code: u8, msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("haest: {}", render::inert(&msg.to_string()));
    ExitCode::from(code)
}

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a subcommand answers on the terminal"
)]
async fn subcommand(cmd: Command, loaded: &Loaded) -> ExitCode {
    let s = &loaded.config.settings;
    match cmd {
        Command::Models => print!("{}", models::render(haest::providers::Catalog::builtin())),
        Command::Sessions { here } => {
            let dir = sessions_dir(&s.data_dir);
            let rows: Vec<String> = list_sessions(&RealFs, &dir)
                .await
                .iter()
                .filter(|info| !here || info.cwd == s.cwd)
                .map(|info| session::format_row(info, !here))
                .collect();
            if rows.is_empty() {
                eprintln!("No saved sessions{}.", if here { " here" } else { "" });
            }
            rows.iter().for_each(|r| println!("{r}"));
        }
        Command::Settings => show::settings_report(loaded)
            .iter()
            .for_each(|l| println!("{}", render::inert(l))),
        Command::Ctl(cmd) => {
            return ctl::run(cmd, &loaded.config.control_dir(), &s.data_dir).await;
        }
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

/// The control socket, when the setting opens one: another program here
/// reaches the conversation through it (`haest ctl`), its input another
/// program's. Detached when the returned value drops. One that cannot open
/// is said, and the run goes on without it.
fn control_socket(
    session: &Session,
    (open, dir): (ControlSocket, PathBuf),
    ui: &TermUi,
) -> Option<Attached> {
    let grant = match open {
        ControlSocket::Off => return None,
        ControlSocket::Command => Grant::command(Origin::Agent),
        // Watch, and a level this command does not know yet: the least access.
        _ => Grant::watch(Origin::Agent),
    };
    let sid = &session.meta().sid;
    match UnixSocket::new(&dir).attach(session.clone(), grant) {
        Ok(attached) => {
            let id = short(sid);
            ui.info(&format!(
                "Control socket open ({open}): haest ctl events {id} --follow"
            ));
            Some(attached)
        }
        Err(e) => {
            ui.warn(&format!("No control socket: {}", report(&e)));
            None
        }
    }
}

/// A peer may answer approval asks: the control socket or the broker link
/// gives `command` access. A run at a terminal then asks both.
fn peers_answer(control: ControlSocket, broker: Option<&BrokerLink>) -> bool {
    matches!(control, ControlSocket::Command) || broker.is_some_and(BrokerLink::answers_asks)
}

/// `1 background job`, `2 background jobs`.
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// haest is exiting: what it started stopped (the background jobs' process
/// groups gone before the runtime shuts down) and the session on disk, each
/// stop said.
async fn shutdown(rt: &Runtime) {
    let stopped = rt.shut_down().await;
    if stopped.programs > 0 {
        let programs = count(stopped.programs, "Code program");
        let line = format!("Stopped {programs} running in the background.");
        rt.hooks().info(&line);
    }
    if stopped.subagents > 0 {
        let line = format!("Stopped {}.", count(stopped.subagents, "subagent"));
        rt.hooks().info(&line);
    }
    if stopped.jobs > 0 {
        let line = format!("Killed {}.", count(stopped.jobs, "background job"));
        rt.hooks().info(&line);
    }
    if stopped.released > 0 {
        let jobs = count(stopped.released, "background job");
        let line = format!("Left {jobs} running for this turn's resume (--resume).");
        rt.hooks().info(&line);
    }
    if stopped.suspended > 0 {
        let agents = count(stopped.suspended, "subagent");
        let line = format!("Suspended {agents}: each goes on at this turn's resume (--resume).");
        rt.hooks().info(&line);
    }
    if stopped.suspended_programs > 0 {
        let programs = count(stopped.suspended_programs, "Code program");
        let line = format!(
            "Suspended {programs} running in the background: each runs again at this turn's resume (--resume)."
        );
        rt.hooks().info(&line);
    }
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

#[tokio::main]
async fn main() -> ExitCode {
    let mut cli = match args::parse_from(std::env::args_os()) {
        Ok(c) => c,
        Err(e) => e.exit(),
    };
    let command = cli.args.command.take();
    let args = &cli.args;
    let env = unicode_vars(std::env::vars_os());
    let cwd = match working_dir(args) {
        Ok(d) => d,
        Err(e) => return fail(2, e),
    };
    let home = env_var(&env, "HOME").unwrap_or("/").to_string();
    if let Some(Command::Acp) = command {
        return acp::serve(env, cli.settings, cwd, home).await;
    }
    let defaults = Settings::bare(cwd, home);
    let mut loaded = match Loader::standard(defaults, env, cli.settings.clone())
        .load(&RealFs)
        .await
    {
        Ok(l) => l,
        Err(e) => return fail(2, load_failed(e)),
    };
    if let Some(cmd) = command {
        return subcommand(cmd, &loaded).await;
    }
    let stdio = loaded.config.stdio;
    // The background session's own process: its terminal is whoever attaches.
    let daemon = args.daemon();
    let print =
        !stdio && daemon.is_none() && (args.print || args.json || !std::io::stdin().is_terminal());
    #[cfg(feature = "daemon")]
    if let Some(code) = daemon::route(args, &mut loaded, stdio, print).await {
        return code;
    }
    #[cfg(not(feature = "daemon"))]
    if loaded.config.background_session && !stdio && !print {
        let note = "background_session is on, but this haest was built without its daemon feature: the conversation runs in this terminal";
        loaded.notes.push(note.into());
    }
    let control = (loaded.config.control_socket, loaded.config.control_dir());
    #[cfg(feature = "daemon")]
    let control_dir = control.1.clone();
    if stdio && (args.print || args.json || args.prompt_text().is_some()) {
        return fail(
            2,
            "--stdio takes its requests on stdin: no prompt, -p or --json with it",
        );
    }
    // The stream first: what the build says is in it, and the terminal shows
    // it (over stdio, the parent reads it from the start; in the background,
    // the log has it). A background session's id is the one it was started
    // under, whose socket the starter waits for.
    let opts = HubOptions {
        ring: loaded.config.event_ring,
        ..HubOptions::default()
    };
    let sid = daemon
        .clone()
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let hub = Hub::new_with_options(sid, opts);
    let ui = TermUi::with_hub(args.json, hub.clone());
    let ui = Arc::new(if stdio { ui.over_stdio() } else { ui });
    let shown = (!stdio).then(|| term::show(&ui, hub.subscribe(0)));
    loaded.notes.iter().for_each(|n| ui.warn(n));
    // What print mode asks, read before the build: with nothing to ask, the
    // run fails having created no session.
    if let Err(why) = args.wake.needs(loaded.config.settings.durable) {
        return ended(hub, shown, 2, why).await;
    }
    let resuming = args.resume.is_some() && loaded.config.settings.durable;
    let input = match print.then(|| print_input(args, resuming)) {
        Some(None) => {
            let why = "nothing to ask: give a prompt, or pipe one on stdin";
            return ended(hub, shown, 2, why).await;
        }
        asked => asked.flatten(),
    };
    // Read once the run is known to go ahead: its token's command may ask
    // for a touch.
    let broker = BrokerLink::of(&loaded);
    let prompter = if stdio || daemon.is_some() {
        CliPrompter::Session(SessionPrompter::new(hub.clone()))
    } else {
        let interactive = ask::interactive(args.json);
        let term = TermPrompter::new(ui.clone(), interactive);
        if interactive.is_ok() && peers_answer(control.0, broker.as_ref()) {
            CliPrompter::Shared(term, SessionPrompter::new(hub.clone()))
        } else {
            CliPrompter::Term(term)
        }
    };
    let opts = cli.build_options();
    let durable = loaded.config.settings.durable;
    let inputs = haest::runtime_inputs(loaded);
    let mut rt = match haest::runtime::build(inputs, ui.clone(), prompter, opts).await {
        Ok(rt) => rt,
        Err(e) => return ended(hub, shown, 2, build_failed(e)).await,
    };
    let watch = match waits::before_turns(&mut rt, &args.wake, input.as_deref(), &hub).await {
        Ok(watch) => watch,
        Err((code, why)) => return ended(hub, shown, code, why).await,
    };
    let brakes = Arc::new(Brakes::of(&rt, durable));
    // Held here, the sandbox lives until haest exits, also when a peer
    // closes the conversation first.
    let sandbox = Sandbox::of(&rt);
    let session = start(rt, hub.clone());
    // In the background no Ctrl+C comes: SIGINT and SIGTERM stop it (serve).
    let interrupts = daemon
        .is_none()
        .then(|| run::watch_interrupts(brakes.clone(), hub.subscribe(hub.last_seq())));
    // The background session opens its own socket, whatever the setting.
    let _control = match daemon {
        Some(_) => None,
        None => control_socket(&session, control, &ui),
    };
    let link = broker.and_then(|broker| broker.attach(&session, &ui));
    // The REPL quits with the session held: what waits never starts.
    let (code, held) = match input {
        #[cfg(feature = "daemon")]
        _ if daemon.is_some() => {
            let code = daemon::serve(&session, &ui, &control_dir, args.prompt_text()).await;
            (code, None)
        }
        _ if stdio => (stdio_mode(&session, &ui).await, None),
        Some(input) => {
            let on = (&*brakes, &hub);
            let code = print_mode(&session, on, &input, &ui, sandbox.as_ref(), watch).await;
            (code, None)
        }
        None => match repl::repl(&session, &ui, args.prompt_text(), sandbox.clone()).await {
            Ok(hold) => (ExitCode::SUCCESS, Some(hold)),
            Err(e) => (fail(1, e), None),
        },
    };
    // What haest stops is said; then the session closes the conversation
    // (MCP servers, the session file) and its stream, which the terminal
    // shows to its end.
    let _ = session
        .with(|rt| Box::pin(async move { shutdown(rt).await }))
        .await;
    session.close().await;
    drop(held);
    if stdio && let Some(sandbox) = &sandbox {
        stdio_lost(&ui, sandbox).await;
    }
    broker::drain(link).await;
    if let Some(shown) = shown {
        let _ = shown.await;
    }
    if let Some(interrupts) = interrupts {
        interrupts.abort();
    }
    code
}

/// A run that ends before its session starts: the stream closes, the
/// terminal shows what it holds, then [`fail`] says why.
async fn ended(
    hub: Hub,
    shown: Option<tokio::task::JoinHandle<()>>,
    code: u8,
    why: impl std::fmt::Display,
) -> ExitCode {
    hub.close();
    if let Some(shown) = shown {
        let _ = shown.await;
    }
    fail(code, why)
}
