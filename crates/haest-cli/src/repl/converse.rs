//! The conversation at the prompt, line after line, until the human quits
//! or it ends under the prompt: the turns that wait run and the answer's
//! ANVIL questions are asked before the prompt opens, the session is held
//! while it is open (unless what arrives wakes it, `wake_on_arrival`), and
//! a quit is guarded by what it would drop.

use haest::{
    runtime::{Sandbox, Ui},
    session::{Hold, SessionError},
};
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
/// is warned of the edits only in `sandbox`.
pub(super) async fn converse(
    session: &Session,
    sandbox: Option<&Sandbox>,
    ui: &TermUi,
    prompt: &Prompt,
    first: Option<String>,
    wakes: bool,
) -> anyhow::Result<Stopped> {
    // The human's last line until the conversation has taken it.
    let mut untaken = None;
    match prompting(session, sandbox, ui, prompt, wakes, first, &mut untaken).await {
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
    ui: &TermUi,
    prompt: &Prompt,
    wakes: bool,
    first: Option<String>,
    untaken: &mut Option<String>,
) -> anyhow::Result<Hold> {
    let mut questions = anvil::questions(session).await?;
    // The lines given back to the prompt so far ([`handle`]).
    let mut given = 0;
    let mut go_on = match first {
        Some(p) => handle(session, ui, prompt, &p, ui.stops_asked(), &mut given).await?,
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
        let (stops, line) =
            counted_as_it_opens(|| ui.stops_asked(), read_or_wake(prompt, ui, waking)).await;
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
                let go_on = handle(session, ui, prompt, &line, stops, &mut given).await?;
                *untaken = None;
                go_on
            }
            Err(ReadlineError::Interrupted) => true,
            Err(ReadlineError::Eof) => false,
            Err(e) => return Err(e.into()),
        };
    }
}

/// What `read` reads, and the human's stops (`stops`) counted as it opens,
/// before it is polled: one counted after it, once the line is in (the read
/// closing, a Ctrl+C or Esc just after Enter), gives the line back
/// (`handle`, T57 round 3 U1). While the read is open none comes (the line
/// editor is raw, the pane is not busy), so a stop in the instant it opens
/// gives back the next line, never one typed before it. A stop counted
/// after `handle` sent the line still reaches the session, which gives the
/// line back unless a turn read it.
async fn counted_as_it_opens<T>(
    stops: impl FnOnce() -> u64,
    read: impl Future<Output = T>,
) -> (u64, T) {
    let opened = stops();
    (opened, read.await)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A stop that lands while the read closes (after its line is in) is
    /// counted after the read opened, so `handle` sees the count move.
    #[tokio::test]
    async fn a_stop_as_the_read_closes_is_counted_after_it_opened() {
        let stops = AtomicU64::new(0);
        let read = async {
            stops.fetch_add(1, Ordering::SeqCst);
            "my line"
        };
        let (opened, line) = counted_as_it_opens(|| stops.load(Ordering::SeqCst), read).await;
        assert_eq!((opened, line), (0, "my line"));
        assert_ne!(stops.load(Ordering::SeqCst), opened, "handle gives it back");
    }
}
