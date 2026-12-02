//! Background sessions: a conversation in a process of its own, with no
//! terminal, that terminals attach to and detach from (`haest --bg`, the
//! `background_session` setting, `haest attach`).
//!
//! `haest --bg` runs its own command line again as `haest --daemon=<id>`
//! ([`start`]), detached from the terminal (a session of its own, stdin
//! `/dev/null`, stdout and stderr into its log), and returns once that
//! process's control socket answers. That process ([`serve`]) serves the
//! conversation on the socket with command access, its input a person's
//! and its approvals answered by whoever is attached, until a `close`
//! (`/stop`, `haest ctl stop`) or SIGTERM. Its log, what a terminal would
//! have shown, is `<data_dir>/background/<id>.log`, kept once it ended.

mod host;
mod slash;
mod spawn;

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use haest::{
    config::{Loaded, Source},
    core::WorkspaceMode,
};

pub(crate) use host::serve;
use spawn::{already_running, start};

use crate::{args::Args, attach, fail, short};

/// Why haest refuses a background session in the sandbox.
pub(crate) const NEEDS_REAL: &str = "a background session needs the real workspace (-w real): the sandbox keeps its edits in memory, where nothing attached could /apply them";

/// Where background sessions' logs go.
pub(crate) fn log_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("background")
}

/// The log of background session `sid`.
pub(crate) fn log_of(data_dir: &Path, sid: &str) -> PathBuf {
    log_dir(data_dir).join(format!("{sid}.log"))
}

/// What a background session changes in what was loaded, or why it cannot
/// run: it needs the real workspace ([`NEEDS_REAL`]), and its approvals
/// wait for whoever attaches, however long that takes (nobody may be
/// attached when one is asked), unless `timeouts` was set, whose `ask`
/// then holds.
pub(crate) fn fit(loaded: &mut Loaded) -> Result<(), &'static str> {
    if loaded.config.settings.workspace != WorkspaceMode::Real {
        return Err(NEEDS_REAL);
    }
    if loaded.resolved.source("timeouts") == Source::Default {
        loaded.config.settings.timeouts.ask = Duration::MAX;
    }
    Ok(())
}

/// Where an interactive run goes before it starts its conversation here
/// (None: it does). `--bg` starts a background session and returns;
/// `background_session` starts one and attaches (not with `-p`, `--json`
/// or `--stdio`: `print`, `stdio`); a background session's own process
/// (`--daemon`) gets what it changes ([`fit`]) and runs on.
pub(crate) async fn route(
    args: &Args,
    loaded: &mut Loaded,
    stdio: bool,
    print: bool,
) -> Option<ExitCode> {
    if args.bg && (stdio || args.print || args.json) {
        let why = "--bg runs the conversation in the background: no -p, --json or --stdio with it";
        return Some(fail(2, why));
    }
    if args.daemon.is_some() {
        return fit(loaded).err().map(|why| fail(2, why));
    }
    if args.bg {
        return Some(background(args, loaded, false).await);
    }
    if loaded.config.background_session && !stdio && !print {
        return Some(background(args, loaded, true).await);
    }
    None
}

/// `--bg`, or (`attach`) an interactive run with `background_session` on:
/// the conversation runs in a process of its own. `--bg` prints its id and
/// returns; otherwise this terminal attaches to it. A `--resume` of a
/// session that already runs in the background starts nothing: `--bg`
/// says so, the other attaches to it.
#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the id on stdout, for a script; what to do with it on stderr"
)]
async fn background(args: &Args, loaded: &mut Loaded, attach: bool) -> ExitCode {
    if let Err(why) = fit(loaded) {
        return fail(2, why);
    }
    let dir = loaded.config.control_dir();
    let running = match &args.resume {
        Some(Some(id)) if !id.is_empty() => already_running(&dir, id).await,
        _ => None,
    };
    let sid = match running {
        Some(sid) => {
            if !attach {
                let id = short(&sid);
                eprintln!("That session already runs in the background, as {id}.");
            }
            sid
        }
        None => match start(&dir, &loaded.config.settings.data_dir).await {
            Ok(sid) => sid,
            Err(why) => return fail(1, why),
        },
    };
    if attach {
        return attach::run(Some(&sid), loaded).await;
    }
    let id = short(&sid);
    println!("{id}");
    eprintln!(
        "Running in the background: haest attach {id} opens it here, haest ctl logs {id} shows its log, haest ctl stop {id} ends it."
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests;
