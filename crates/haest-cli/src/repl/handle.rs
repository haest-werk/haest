//! One line the human typed, on its way to the conversation ([`handle`]):
//! a slash command run, or text sent as the human's turn ([`send`]), or
//! given back to the prompt when the human stopped first.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use haest::{
    runtime::{Slash, Ui},
    session::{Hold, Input, SessionError},
};
use tokio_util::sync::CancellationToken;

use super::{EXPAND, TERMINAL_HELP, theme};
use crate::{
    prompt::Prompt,
    run::{self, Session},
    term::TermUi,
};

/// `text` as the human's turn, after the turns that waited: it is queued
/// while `hold` still holds, then the hold goes, and this returns once the
/// turn ends or the gate refused it (either way the prompt is back). False
/// when the conversation gave it back unread: the human stopped before a
/// turn read it ([`SessionError::Unread`]), or its second try also ended
/// before reading it ([`SessionError::Unreadable`]). The prompt puts it
/// back.
///
/// # Errors
///
/// [`SessionError::Closed`], when the conversation ended.
pub(super) async fn send(
    session: &Session,
    hold: Hold,
    text: String,
) -> Result<bool, SessionError> {
    let turn = session.send_input(Input::human(text))?;
    drop(hold);
    let end = turn.await;
    Ok(!matches!(
        end,
        Err(SessionError::Unread | SessionError::Unreadable)
    ))
}

/// One line the human typed: a slash command runs on the conversation;
/// text goes as the human's turn, after the turns that waited. False =
/// quit. Ctrl+C gives up a command that does not end (a mod's that never
/// answers).
///
/// `stops`: how many stops the human had asked for
/// ([`TermUi::stops_asked`]) as the line's read opened. One asked since
/// (the turn that waited for the line ran first) gives the line back
/// unsent, as the stop gives back what the conversation took and did not
/// read. `sent`: how many lines this prompt sent so far, the lines the
/// pane sent at once during a turn included (`steer.rs`): the line takes
/// its place in the order sent from it, which places it among the texts
/// given back ([`Prompt::give_back`]) when one stop gives back several.
pub(super) async fn handle(
    session: &Session,
    ui: &TermUi,
    prompt: &Prompt,
    (line, stops): (&str, u64),
    sent: &AtomicU64,
) -> anyhow::Result<bool> {
    let at = sent.fetch_add(1, Ordering::SeqCst);
    let interrupt = tokio::signal::ctrl_c();
    let give_back = |text: &str| prompt.give_back(at, text);
    handle_on(session, ui, (line, stops), give_back, interrupt).await
}

/// How far a line got through
/// [`Runtime::slash`](haest::runtime::Runtime::slash) before Ctrl+C
/// stopped it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reached {
    /// Its job never started: nothing ran.
    Nothing,
    /// A command began, and may have run part of the way.
    Command,
    /// It was to go out as a turn ([`Slash::Send`]): text, a word the
    /// conversation does not know as a command, a skill's or mod's prompt.
    Send,
}

/// [`handle`], with Ctrl+C as `interrupt`, and `give_back` putting a text
/// back where the human types. Stopped before the line was sent, it comes
/// back as typed when nothing ran yet or it was to go out as a turn
/// (text, a skill's or mod's prompt, though a mod's handler may have run
/// to make it); a command stopped while it ran is said stopped and its
/// line dropped. How far it got is the conversation's call, not the
/// text's.
pub(super) async fn handle_on(
    session: &Session,
    ui: &TermUi,
    (line, stops): (&str, u64),
    mut give_back: impl FnMut(&str),
    interrupt: impl Future<Output = std::io::Result<()>>,
) -> anyhow::Result<bool> {
    if line.trim().strip_prefix('/') == Some(EXPAND) {
        ui.term.lock().unwrap().expand();
        return Ok(true);
    }
    if let Some(name) = theme::command(line) {
        theme::theme(session, ui, name).await?;
        return Ok(true);
    }
    let help = line.trim() == "/help";
    // Held, so the line is queued before a turn could start that it would
    // be steered into.
    let hold = session.hold().await?;
    if ui.stops_asked() != stops {
        give_back(line);
        return Ok(true);
    }
    let typed = line.to_string();
    let (outcome, reached) = resolve(session, typed.clone(), interrupt).await;
    let Some(outcome) = outcome else {
        match reached {
            Reached::Command => ui.warn("Stopped the command."),
            Reached::Nothing | Reached::Send => give_back(&typed),
        }
        return Ok(true);
    };
    let outcome = outcome?;
    if help {
        ui.info(TERMINAL_HELP);
    }
    match outcome {
        Slash::Send(text) => {
            if !send(session, hold, text).await? {
                // As the human typed it, not what it expanded to.
                give_back(&typed);
            }
            Ok(true)
        }
        Slash::Exit => Ok(false),
        // Done, or an outcome newer than this host: the prompt is back.
        _ => Ok(true),
    }
}

/// `line` through [`Runtime::slash`](haest::runtime::Runtime::slash) on
/// the conversation, unless `interrupt` comes first (then None, after the
/// command's [`STOP_GRACE`](run::STOP_GRACE)): what it resolved to, and
/// how far it got.
async fn resolve(
    session: &Session,
    line: String,
    interrupt: impl Future<Output = std::io::Result<()>>,
) -> (Option<Result<Slash, SessionError>>, Reached) {
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let reached = Arc::new(Mutex::new(Reached::Nothing));
    let at = reached.clone();
    let resolved = session.with(move |rt| {
        Box::pin(async move {
            *at.lock().unwrap() = Reached::Command;
            let slash = rt.slash(&line, &stop).await;
            if matches!(slash, Slash::Send(_)) {
                *at.lock().unwrap() = Reached::Send;
            }
            slash
        })
    });
    let outcome = run::stop_on(interrupt, &cancel, run::STOP_GRACE, resolved).await;
    let reached = *reached.lock().unwrap();
    (outcome, reached)
}
