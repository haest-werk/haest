//! The interactive conversation: a line editor with history, slash commands,
//! one turn per line. Ctrl+D (or /exit) quits, once haest has said what that
//! drops (edits only in the sandbox, turns that wait), and Ctrl+D runs none
//! of those turns; Ctrl+C at the prompt clears the line.
//!
//! Turns the human did not start (`inbox.rs`) never run under the open
//! prompt: the prompt reads the terminal (an approval ask would fight it
//! for stdin, Ctrl+C would only clear the line). With `wake_on_arrival =
//! auto` (PLAN D93) nothing is held while the prompt reads: what arrives
//! starts its turn by itself, the prompt gives way as it starts, and the
//! turn runs as any other (Ctrl+C stops it, its approvals are asked as the
//! terminal's question); the prompt opens again after it on what was
//! typed. The prompt gives way to an approval ask too (a background
//! subagent's), which is asked at once. The human's own line is still
//! queued under a hold, so it is never steered into a turn that started
//! meanwhile.
//!
//! With `off`, or where the prompt cannot give way (rustyline prints above
//! its prompt only when stdin and stdout are terminals), the prompt holds
//! the session: what arrives is announced ABOVE it and runs as soon as the
//! prompt returns (Enter on an empty line runs it at once; a typed line
//! runs after it, since it came first), and an approval ask waits for Enter
//! there. Whatever arrives during a turn is steered into it, and what is
//! left runs right after.
//!
//! An answer that ends a turn with ANVIL blocks of the kinds the `anvil`
//! setting asks has them asked before the prompt opens (`anvil.rs`); the
//! answers go as the human's next turn. Ctrl+D or Ctrl+C there leaves them
//! unanswered, and the prompt opens; input another program sends meanwhile
//! leaves them too, and its turn runs next (unless the gate on turns the
//! human did not start holds it for their next message).
//!
//! The conversation may end under the prompt: a peer with command access
//! closes it, or it fails. The prompt says so at once, with what leaving
//! would drop. The sandbox is haest's until it exits, so /changes and /apply
//! still work then; every other line, and Ctrl+D, leaves, guarded as a quit.

mod converse;
mod ended;
mod handle;
mod quit;
mod steer;
mod theme;

use std::sync::{Arc, atomic::AtomicU64};

use haest::{
    runtime::{Sandbox, Ui},
    session::{Hold, SessionError},
};
use tokio::{sync::watch, task::JoinHandle};

use self::{
    converse::{Stopped, converse},
    ended::{after_the_end, say_the_end},
    handle::{handle, send},
    steer::send_at_once,
};
use crate::{
    prompt::Prompt,
    render::{Mascot, Welcome},
    run::Session,
    term::{Runtime, TermUi},
};

/// The terminal's own command: it shows what this terminal drew, so the
/// conversation never hears of it.
const EXPAND: &str = "expand";

/// What `/help` adds of this terminal's own.
const TERMINAL_HELP: &str = "In this terminal: /expand shows the last tool output it cut short, whole (Ctrl+O in the TUI); /theme picks the colors haest draws in, each shown on the spot.";

/// The next line at `prompt`, which opens once the terminal has drawn what
/// the stream holds (the turn that ended, with the line that ends it, and
/// what was said since): under it, never among it. The terminal is the
/// prompt's meanwhile (an approval ask waits for it to return), and a line
/// printed now lands above it. `opens` runs as the read opens
/// ([`Prompt::read_until`]).
async fn read(
    prompt: &Prompt,
    ui: &TermUi,
    opens: impl FnOnce(),
) -> anyhow::Result<rustyline::Result<String>> {
    ui.shown_so_far().await;
    prompt.read(&ui.term, ui.reader.stdin(), opens).await
}

/// [`read`], or None once the prompt gives way, when it `wakes`: a turn of
/// the conversation runs, or an approval ask wants the terminal
/// ([`Prompt::read_until`]).
async fn read_or_wake(
    prompt: &Prompt,
    ui: &TermUi,
    wakes: bool,
    opens: impl FnOnce(),
) -> anyhow::Result<Option<rustyline::Result<String>>> {
    if !wakes {
        return read(prompt, ui, opens).await.map(Some);
    }
    ui.shown_so_far().await;
    let mut runs = ui.term.lock().unwrap().turn_runs();
    let gives_way = async {
        tokio::select! {
            () = a_turn_runs(&mut runs) => {}
            () = ui.reader.wanted() => {}
        }
    };
    prompt
        .read_until(&ui.term, ui.reader.stdin(), gives_way, opens)
        .await
}

/// Resolves once a turn of the conversation runs, as the terminal draws
/// the stream (`Renderer::turn_runs`): one drawn running already, or the
/// next to start (an arrival's, another program's input). The terminal
/// gives the open line prompt way itself as it draws that turn's status,
/// before the turn's first line, so the turn never lands above the prompt
/// however late this is polled (PLAN D93, review N7). Never once the
/// conversation has ended: the prompt is told that on its own.
async fn a_turn_runs(runs: &mut watch::Receiver<bool>) {
    if runs.wait_for(|runs| *runs).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// What the banner says of the conversation, and where the line history
/// is kept.
fn welcome(rt: &Runtime) -> (Welcome, std::path::PathBuf) {
    let welcome = Welcome {
        model: rt.agent().model_spec().to_string(),
        effort: rt.agent().effort().map(|e| e.to_string()),
        workspace: rt.agent().deps().shared().workspace().mode(),
        restored: rt.agent().history().len(),
        mascot: Mascot::now(),
    };
    (welcome, rt.hooks().settings().data_dir.join("history"))
}

/// The quit's last line: how to go on with this conversation, once it has
/// one to go on with.
async fn say_how_to_resume(session: &Session, ui: &TermUi) {
    let id = session
        .with(|rt| {
            let said = !rt.agent().history().is_empty();
            Box::pin(async move { said.then(|| rt.session_id().to_string()) })
        })
        .await;
    if let Ok(Some(id)) = id {
        ui.info(&format!(
            "Resume this conversation with haest --resume {id}"
        ));
    }
}

/// A task stopped when this drops.
struct Stops(JoinHandle<()>);

impl Drop for Stops {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The slash commands and skills a line may start with, for Tab in the pane.
async fn commands(session: &Session) -> Vec<String> {
    match session.inventory().await {
        Ok(inventory) => inventory
            .commands
            .into_iter()
            .chain(inventory.skills)
            .chain([EXPAND.to_owned(), theme::THEME.to_owned()])
            .collect(),
        Err(_) => vec![EXPAND.to_owned(), theme::THEME.to_owned()],
    }
}

/// The conversation at the prompt, until the human quits. The session is
/// still held then: the caller lets go of the [`Hold`] only once the session
/// is closed, so nothing that waited starts on the way out. When the
/// conversation ends under the prompt, the human has the sandbox until they
/// leave ([`after_the_end`]), and then it is [`SessionError::Closed`].
/// `pane`: the prompt is the TUI's pane (`ui = "tui"`). `wake_on_arrival`:
/// what arrives while the prompt reads starts its turn by itself, where
/// the prompt gives way ([`Prompt::gives_way`]).
pub(crate) async fn repl(
    session: &Session,
    ui: &Arc<TermUi>,
    first: Option<String>,
    sandbox: Option<Sandbox>,
    pane: bool,
    wake_on_arrival: bool,
) -> anyhow::Result<Hold> {
    // Said only while the human is here: stopped when this returns, before
    // the human's quit closes the conversation.
    let _end = Stops(tokio::spawn(say_the_end(ui.clone(), sandbox.clone())));
    // None: the conversation ended before the prompt first opened.
    let history = match session
        .with(|rt| Box::pin(async move { welcome(rt) }))
        .await
    {
        Ok((welcome, history)) => {
            ui.term.lock().unwrap().banner(&welcome);
            Some(history)
        }
        Err(SessionError::Closed) => None,
        Err(e) => return Err(e.into()),
    };
    let prompt = Prompt::open(&ui.term, history.as_deref(), pane, Some(ui.clone()))?;
    let wakes = wake_on_arrival && prompt.gives_way();
    if matches!(prompt, Prompt::Pane(_)) {
        prompt.commands(commands(session).await);
    }
    // The lines this prompt sent, in order; in the pane, a line typed
    // while a turn runs goes to the conversation at once (T68).
    let sent = Arc::new(AtomicU64::new(0));
    let at_once = prompt.steered().map(|steered| {
        let send = send_at_once(session.clone(), ui.clone(), steered, sent.clone());
        Stops(tokio::spawn(send))
    });
    let stopped = match history {
        Some(_) => {
            let at = (&**ui, &prompt);
            converse(session, sandbox.as_ref(), at, first, wakes, &sent).await
        }
        None => Ok(Stopped::Ended(None)),
    };
    // Stopped before the pane closes: it holds a way to the pane, which
    // waits for every such way to go before it closes.
    drop(at_once);
    let quit = match stopped {
        Ok(Stopped::Quit(hold)) => {
            say_how_to_resume(session, ui).await;
            Ok(hold)
        }
        Ok(Stopped::Ended(line)) => after_the_end(ui, &prompt, sandbox.as_ref(), line)
            .await
            .and(Err(SessionError::Closed.into())),
        Err(e) => Err(e),
    };
    if let Some(history) = &history {
        prompt.save(history);
    }
    prompt.close().await;
    quit
}

#[cfg(test)]
mod tests;
