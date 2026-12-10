//! Lines the human types in the pane while no read waits for one (a turn
//! runs), sent to the conversation at once ([`send_at_once`], T68): the
//! session steers each into the running turn at its next step, or holds
//! it for a turn of its own, as `queued_input` says. Nothing is held here.
//! Each is drawn as the human's turn when it enters the conversation
//! (`render/steered.rs`), and one the conversation gives back unread (the
//! human stopped first, T57) goes back into the composer, in the order
//! sent.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use haest::session::{Input, SessionError};
use tokio::task::JoinSet;

use crate::{
    run::Session,
    term::TermUi,
    tui::{GiveBack, Steered},
};

/// Each line `steered` hands over, sent as the human's input at once, its
/// place in the order sent taken from `sent` (shared with the prompt's own
/// lines, `handle`), until the pane is gone. What became of each is heard
/// here too: stopped (dropped), this stops hearing it, so nothing it holds
/// keeps the pane open.
pub(super) async fn send_at_once(
    session: Session,
    ui: Arc<TermUi>,
    mut steered: Steered,
    sent: Arc<AtomicU64>,
) {
    let mut ends = JoinSet::new();
    loop {
        let line = tokio::select! {
            line = steered.recv() => match line {
                Some(line) => line,
                None => return,
            },
            Some(_) = ends.join_next(), if !ends.is_empty() => continue,
        };
        let at = sent.fetch_add(1, Ordering::SeqCst);
        // Known to the terminal before the session can land it.
        ui.term.lock().unwrap().steering(line.clone());
        let (ui, back) = (ui.clone(), steered.back());
        match session.send_input(Input::human(line.clone())) {
            Ok(turn) => {
                ends.spawn(async move { ended(&ui, &back, at, &line, turn.await.map(drop)) });
            }
            // The conversation ended: the line is the human's again.
            Err(e) => ended(&ui, &back, at, &line, Err(e)),
        }
    }
}

/// The line sent `at`th ended `end`: read, it stays drawn; given back
/// unread or never taken, it goes back into the composer.
fn ended(ui: &TermUi, back: &GiveBack, at: u64, line: &str, end: Result<(), SessionError>) {
    let mut term = ui.term.lock().unwrap();
    match end {
        Ok(()) => term.steered_read(line),
        // The human stopped first (T57, unread), the conversation is
        // gone, or a gate refused it: the line never entered, and typed
        // text is never dropped silently - back into the composer.
        Err(_) => {
            term.unsteered(line);
            back.give_back(at, line);
        }
    }
}
