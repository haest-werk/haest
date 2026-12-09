//! Print mode (`-p`, `--json`, or a pipe on stdin): one turn, then haest
//! exits with how it went.

use std::{
    io::{IsTerminal, Read},
    process::ExitCode,
};

use haest::{
    runtime::{Sandbox, Slash},
    session::{Hub, SessionError},
    wire::Level,
};
use tokio_util::sync::CancellationToken;

use crate::{
    args::Args,
    run::{self, Brakes, Session},
    term::TermUi,
    waits,
};

/// The prompt words, else everything on stdin. A durable resume
/// (`resuming`) may ask nothing: it goes on with the turn the session
/// stopped part way in, so an empty input, and a terminal on stdin is not
/// read.
pub(crate) fn print_input(args: &Args, resuming: bool) -> Option<String> {
    if let Some(text) = args.prompt_text() {
        return Some(text);
    }
    if resuming && std::io::stdin().is_terminal() {
        return Some(String::new());
    }
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).ok()?;
    if text.trim().is_empty() {
        resuming.then(String::new)
    } else {
        Some(text)
    }
}

/// What a `-p` run that ends with changes only in the sandbox says to do.
const PRINT_HINT: &str =
    "Run with -w real to edit the project directly, or interactively and /apply.";

/// `input` asked once ([`print_input`], read before the build); none for a
/// durable turn a resume goes on with (`watch`, which says how it exits).
pub(crate) async fn print_mode(
    session: &Session,
    (brakes, hub): (&Brakes, &Hub),
    input: &str,
    ui: &TermUi,
    sandbox: Option<&Sandbox>,
    watch: waits::Watch,
) -> ExitCode {
    let code = if watch.resumed {
        run::settle(session, brakes).await;
        ExitCode::FAILURE
    } else {
        print_turn(session, brakes, input).await
    };
    let code = watch.exit_code(hub, code).await;
    let waits = code == ExitCode::from(waits::WAITING);
    let asked = session
        .with(move |rt| {
            Box::pin(async move {
                if waits {
                    waits::tell_it_waits(rt);
                }
                let lost = match Sandbox::of(rt) {
                    Some(sandbox) => sandbox.unapplied().await,
                    None => None,
                };
                if let Some(lost) = lost {
                    rt.hooks().warn(&format!("{lost}\n{PRINT_HINT}"));
                }
            })
        })
        .await;
    // A peer closed the conversation first. The sandbox is still haest's,
    // and is asked once the stream has ended, when nothing changes it more.
    if asked.is_err()
        && let Some(sandbox) = sandbox
    {
        ui.shown().await;
        if let Some(lost) = sandbox.unapplied().await {
            let text = format!("{lost}\n{PRINT_HINT}");
            ui.tell_after_the_end(Level::Warning, &text).await;
        }
    }
    code
}

/// Print mode's own turn on `input`, then what waits; how it exits.
async fn print_turn(session: &Session, brakes: &Brakes, input: &str) -> ExitCode {
    let input = input.to_string();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let outcome = run::unless_interrupted(
        &cancel,
        session.with(move |rt| Box::pin(async move { rt.slash(&input, &stop).await })),
    )
    .await;
    match outcome {
        None => {
            brakes.warn("Stopped the command.");
            ExitCode::from(130)
        }
        Some(Ok(Slash::Send(text))) => match run::human(session, text).await {
            Ok(end) => {
                // Interrupted: the human wants out, not the background work's answers.
                if end.stop_reason != haest::StopReason::Aborted {
                    run::settle(session, brakes).await;
                }
                run::exit_code(&end)
            }
            // Ctrl+C before the turn read it: stopped as an ended turn is.
            Err(SessionError::Unread) => {
                brakes.warn("Stopped before the turn read the input.");
                ExitCode::from(130)
            }
            Err(_) => ExitCode::FAILURE,
        },
        // Done, Exit, or an outcome newer than this host: nothing to run.
        Some(Ok(_)) => ExitCode::SUCCESS,
        Some(Err(_)) => ExitCode::FAILURE,
    }
}
