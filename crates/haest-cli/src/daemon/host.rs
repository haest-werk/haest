//! The background session's own process (`haest --daemon=<id>`): the
//! conversation on its control socket, with no terminal.

use std::{path::Path, process::ExitCode, sync::Arc};

use haest::{
    core::error::report,
    runtime::Ui,
    session::{Backend, Input},
    transport::{Ended, Grant, UnixSocket},
    wire::Origin,
};
use tokio::signal::unix::{SignalKind, signal};

use crate::{run::Session, slash::SlashBackend, term::TermUi};

/// What a background session says to a line that would quit a terminal.
const NO_EXIT: &str = "/exit leaves a terminal: a background session goes on. /detach leaves it, /stop (or haest ctl stop) ends it.";

/// Serve `session` on its control socket in `dir` until the conversation
/// ends (a `close`: `/stop`, `haest ctl stop`) or SIGTERM or SIGINT asks
/// it to; the caller then closes it, saving it. `first`, the command
/// line's prompt, is its first input, a slash command too.
///
/// Whoever connects may drive it, as a person at its terminal would
/// (command access, the input a person's): the socket is the user's own
/// (0600, in a 0700 dir), and attaching is how a person reaches a session
/// with no terminal. SIGHUP is ignored: no terminal is there to hang up.
pub(crate) async fn serve(
    session: &Session,
    ui: &Arc<TermUi>,
    dir: &Path,
    first: Option<String>,
) -> ExitCode {
    let backend = Arc::new(SlashBackend::new(session.clone(), ui.clone(), NO_EXIT));
    let grant = Grant::command(Origin::Human);
    let socket = match UnixSocket::new(dir)
        .with_detached(true)
        .attach(backend.clone(), grant)
    {
        Ok(socket) => socket,
        Err(e) => {
            ui.error(&format!(
                "No control socket, so nothing could reach this session: {}",
                report(&e)
            ));
            return ExitCode::FAILURE;
        }
    };
    let signals = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    );
    let (Ok(mut term), Ok(mut int), Ok(mut hup)) = signals else {
        ui.error("Cannot watch for SIGTERM: the background session stops here.");
        return ExitCode::FAILURE;
    };
    if let Some(first) = first {
        // A task of its own: the socket answers meanwhile, and a slash
        // command may take a while.
        let backend = backend.clone();
        tokio::spawn(async move { backend.submit(Input::human(first)).await });
    }
    let ended = socket.ended();
    tokio::pin!(ended);
    loop {
        tokio::select! {
            why = &mut ended => return match why {
                Ended::Closed => ExitCode::SUCCESS,
                other => {
                    ui.error(&format!("The control socket stopped: {other}"));
                    ExitCode::FAILURE
                }
            },
            _ = term.recv() => {
                ui.info("Stopped by SIGTERM: the session is saved.");
                return ExitCode::SUCCESS;
            }
            _ = int.recv() => {
                ui.info("Stopped by SIGINT: the session is saved.");
                return ExitCode::SUCCESS;
            }
            _ = hup.recv() => {}
        }
    }
}
