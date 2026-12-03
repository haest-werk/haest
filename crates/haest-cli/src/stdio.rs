//! `--stdio`: a parent process drives the conversation over stdin and
//! stdout.

use std::{io::Write, process::ExitCode, sync::Arc};

use haest::{
    core::error::report,
    runtime::{Sandbox, SlashBackend},
    transport::{Ended, Grant, Stdio},
    wire::{Level, Origin, encode_line},
};

use crate::{fail, render, run::Session, term::TermUi};

/// What a `--stdio` parent's `/exit` is told: no terminal is there to quit.
const STDIO_NO_EXIT: &str =
    "/exit leaves a terminal: over --stdio, close stdin or send close to end the conversation.";

/// Driven by the parent process over stdin and stdout, as a person at a
/// terminal would drive it, until stdin closes (once what it asked has
/// finished) or it sends `close`. A turn's text that starts with `/` is a
/// slash command, as at haest's own prompt (`/compact`, `/apply`, a skill).
pub(crate) async fn stdio_mode(session: &Session, ui: &Arc<TermUi>) -> ExitCode {
    let backend = Arc::new(SlashBackend::new(
        session.clone(),
        ui.clone(),
        STDIO_NO_EXIT,
    ));
    let attached = Stdio::process().attach(backend, Grant::command(Origin::Human));
    match attached.ended().await {
        Ended::PeerLeft | Ended::Closed => ExitCode::SUCCESS,
        Ended::Failed(e) => fail(1, format!("reading stdin: {}", report(&e))),
        other => fail(1, format!("the connection ended: {other}")),
    }
}

/// A `--stdio` run is over, its conversation closed: what the sandbox still
/// holds goes when haest exits, now, too late for the parent's `/apply`
/// (a turn while the conversation is open). So it is said, as print mode says it: on stdout as
/// the stream's last frame (the connection has ended, so it is written
/// here) and on stderr. Asked once the conversation has closed, so nothing
/// changes the sandbox after.
pub(crate) async fn stdio_lost(ui: &TermUi, sandbox: &Sandbox) {
    let Some(lost) = sandbox.unapplied().await else {
        return;
    };
    let text = format!("{lost}\nRun with -w real to edit the project directly.");
    if let Some(frame) = ui.last_notice(Level::Warning, &text).await {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(encode_line(&*frame).as_bytes());
        let _ = out.flush();
    }
    let _ = writeln!(std::io::stderr().lock(), "{}", render::inert(&text));
}
