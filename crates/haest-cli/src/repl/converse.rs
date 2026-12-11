//! The conversation at the prompt, line after line, until the human quits
//! or it ends under the prompt: the turns that wait run and the answer's
//! ANVIL questions are asked before the prompt opens, the session is held
//! while it is open (unless what arrives wakes it, `wake_on_arrival`), and
//! a quit is guarded by what it would drop.

use haest::{
    runtime::{Sandbox, Ui},
    session::{Hold, SessionError},
};
use std::sync::atomic::AtomicU64;

use rustyline::error::ReadlineError;

use super::{
    handle,
    quit::{QuitGuard, before_quitting},
    read_or_wake, send,
};
use crate::{
    anvil::{self, Then},
    prompt::Prompt,
    run::Session,
    term::TermUi,
};

/// Said when the stop gave back the answers to the answer's questions.
const ANSWERS_GIVEN_BACK: &str = "Your answers to the questions were not sent: the stop came first. Type them as your message to send them.";

/// How the conversation at the prompt stopped.
pub(super) enum Stopped {
    /// The human quit; the session is still held.
    Quit(Hold),
    /// The conversation ended under the prompt, with the line the human
    /// typed as it did, which it never took: Enter on an empty line and
    /// Ctrl+D come as an empty one, a wish to leave.
    Ended(Option<String>),
}

/// Whether `e` is the conversation's end.
fn ended(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref::<SessionError>(), Some(SessionError::Closed))
}

/// The conversation at the prompt, until the human quits or it ends. A quit
/// is warned of the edits only in `sandbox`. `sent`: how many lines this
/// prompt sent, shared with the pane's lines sent at once ([`handle()`]).
pub(super) async fn converse(
    session: &Session,
    sandbox: Option<&Sandbox>,
    (ui, prompt): (&TermUi, &Prompt),
    first: Option<String>,
    wakes: bool,
    sent: &AtomicU64,
) -> anyhow::Result<Stopped> {
    // The human's last line until the conversation has taken it.
    let mut untaken = None;
    let at = (ui, prompt, sent);
    match prompting(session, sandbox, at, wakes, first, &mut untaken).await {
        Err(e) if ended(&e) => Ok(Stopped::Ended(untaken)),
        quit => quit.map(Stopped::Quit),
    }
}

/// [`converse`] until the human quits: the session is still held then. The
/// conversation's end is [`SessionError::Closed`], with the line the human
/// typed as it came in `untaken` ([`Stopped::Ended`]). `wakes`: nothing is
/// held while the prompt reads, so what arrives starts its turn by itself,
/// and the read gives way as it starts, or as an approval ask wants the
/// terminal.
async fn prompting(
    session: &Session,
    sandbox: Option<&Sandbox>,
    (ui, prompt, sent): (&TermUi, &Prompt, &AtomicU64),
    wakes: bool,
    first: Option<String>,
    untaken: &mut Option<String>,
) -> anyhow::Result<Hold> {
    let mut questions = anvil::questions(session).await?;
    let mut go_on = match first {
        Some(p) => handle(session, ui, prompt, (&p, ui.stops_asked()), sent).await?,
        None => true,
    };
    let mut guard = QuitGuard::default();
    // Kept from a Ctrl+D to the quit it asks for: what waits starts only if
    // the human goes on.
    let mut held: Option<Hold> = None;
    loop {
        if go_on {
            guard.went_on();
            // Every turn that waits runs before the prompt opens.
            session.idle().await;
        }
        // No turn starts while the answer's questions are asked or a quit
        // is decided, nor while the prompt is open unless it `wakes`; the
        // terminal is the prompt's (an approval ask waits for it to
        // return).
        let hold = match held.take() {
            Some(hold) => hold,
            None => session.hold().await?,
        };
        if go_on {
            // The answer's ANVIL questions, asked before the prompt opens
            // (still held: nothing starts meanwhile). The answers go as the
            // human's next turn, after what already waited.
            match anvil::ask(session, ui, &mut questions).await? {
                Then::Prompt => {}
                // Another program's input goes first, with no key pressed
                // (it runs, or the gate holds it for the human's message).
                Then::MovedOn => {
                    drop(hold);
                    continue;
                }
                Then::Stamps(stamps) => {
                    // The answers to the questions, not typed text: given
                    // back, they are not put back, and the human hears so.
                    if !send(session, hold, stamps).await? {
                        ui.warn(ANSWERS_GIVEN_BACK);
                    }
                    continue;
                }
            }
        } else {
            let lost = before_quitting(session, sandbox).await?;
            match guard.quit(lost) {
                Some(lost) => ui.warn(&lost),
                None => return Ok(hold),
            }
        }
        // Waking, the hold goes before the read: a turn that starts by
        // itself withdraws it, and the prompt opens again after the turn.
        // The human's own line is still queued under a hold (`handle`),
        // never steered into a turn that started meanwhile. A quit asked
        // for (warned of above) is decided held: nothing that waits starts
        // unless the human goes on.
        let waking = wakes && go_on;
        ui.term.lock().unwrap().set_wakes(waking);
        let hold = (!waking).then_some(hold);
        // The human's stops as the read opens: one after it gives the line
        // back (`handle`). Counted only there: no line is read without it.
        let stops = std::cell::Cell::default();
        let opens = || stops.set(ui.stops_asked());
        let line = read_or_wake(prompt, ui, waking, opens).await;
        let stops = stops.get();
        let Some(line) = line? else {
            go_on = true;
            continue;
        };
        *untaken = match &line {
            Ok(line) => Some(line.clone()),
            Err(ReadlineError::Eof) => Some(String::new()),
            Err(_) => None,
        };
        // Ctrl+D asks to quit: held, so whether it may is decided before
        // anything that waits can start.
        if matches!(line, Err(ReadlineError::Eof)) {
            held = Some(match hold {
                Some(hold) => hold,
                None => session.hold().await?,
            });
        } else {
            drop(hold);
        }
        go_on = match line {
            Ok(line) if line.trim().is_empty() => true,
            Ok(line) => {
                prompt.remember(&line);
                // What arrived while the prompt was open came first.
                session.idle().await;
                let go_on = handle(session, ui, prompt, (&line, stops), sent).await?;
                *untaken = None;
                go_on
            }
            Err(ReadlineError::Interrupted) => true,
            Err(ReadlineError::Eof) => false,
            Err(e) => return Err(e.into()),
        };
    }
}
