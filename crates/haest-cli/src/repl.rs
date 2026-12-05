//! The interactive conversation: a line editor with history, slash commands,
//! one turn per line. Ctrl+D (or /exit) quits, once haest has said what that
//! drops (edits only in the sandbox, turns that wait), and Ctrl+D runs none
//! of those turns; Ctrl+C at the prompt clears the line.
//!
//! Turns the human did not start (`inbox.rs`) never run under an open prompt:
//! the prompt owns the terminal (an approval ask would fight it for stdin) and
//! output would land in the half-typed line. So the prompt holds the session
//! (no turn starts while it is open); one that arrives meanwhile is announced
//! ABOVE it (rustyline's external printer), and runs as soon as the prompt
//! returns: Enter on an empty line runs it at once; a typed line runs after
//! it, since it came first. Whatever arrives during a turn is steered into
//! it, and what is left runs right after.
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

mod ended;
mod quit;
mod theme;

use std::sync::Arc;

use haest::{
    runtime::{Sandbox, Slash, Ui},
    session::{Hold, Input, SessionError},
};
use rustyline::error::ReadlineError;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use self::{
    ended::{after_the_end, say_the_end},
    quit::{QuitGuard, before_quitting},
};
use crate::{
    anvil::{self, Then},
    prompt::Prompt,
    render::{Mascot, Welcome},
    run::{self, Session},
    term::{Runtime, TermUi},
};

/// `text` as the human's turn, after the turns that waited: it is queued
/// while `hold` still holds, then the hold goes, and this returns once the
/// turn ends or the gate refused it (either way the prompt is back).
///
/// # Errors
///
/// [`SessionError::Closed`], when the conversation ended.
async fn send(session: &Session, hold: Hold, text: String) -> Result<(), SessionError> {
    let turn = session.send_input(Input::human(text))?;
    drop(hold);
    let _ = turn.await;
    Ok(())
}

/// The terminal's own command: it shows what this terminal drew, so the
/// conversation never hears of it.
const EXPAND: &str = "expand";

/// What `/help` adds of this terminal's own.
const TERMINAL_HELP: &str = "In this terminal: /expand shows the last tool output it cut short, whole (Ctrl+O in the TUI); /theme picks the colors haest draws in, each shown on the spot.";

/// One line the human typed: a slash command runs on the conversation; text
/// goes as the human's turn, after the turns that waited. False = quit.
/// Ctrl+C gives up a command that does not end (a mod's that never answers).
async fn handle(session: &Session, ui: &TermUi, line: &str) -> anyhow::Result<bool> {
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
    let line = line.to_string();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let resolved = session.with(move |rt| Box::pin(async move { rt.slash(&line, &stop).await }));
    let Some(outcome) = run::unless_interrupted(&cancel, resolved).await else {
        ui.warn("Stopped the command.");
        return Ok(true);
    };
    let outcome = outcome?;
    if help {
        ui.info(TERMINAL_HELP);
    }
    match outcome {
        Slash::Send(text) => {
            send(session, hold, text).await?;
            Ok(true)
        }
        Slash::Exit => Ok(false),
        // Done, or an outcome newer than this host: the prompt is back.
        _ => Ok(true),
    }
}

/// The next line at `prompt`, which opens once the terminal has drawn what
/// the stream holds (the turn that ended, with the line that ends it, and
/// what was said since): under it, never among it. The terminal is the
/// prompt's meanwhile (an approval ask waits for it to return), and a line
/// printed now lands above it.
async fn read(prompt: &Prompt, ui: &TermUi) -> anyhow::Result<rustyline::Result<String>> {
    ui.shown_so_far().await;
    prompt.read(&ui.term, &ui.stdin).await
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

/// How the conversation at the prompt stopped.
enum Stopped {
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

/// The conversation at the prompt, until the human quits or it ends.
async fn converse(
    session: &Session,
    ui: &TermUi,
    prompt: &Prompt,
    first: Option<String>,
) -> anyhow::Result<Stopped> {
    // The human's last line until the conversation has taken it.
    let mut untaken = None;
    match prompting(session, ui, prompt, first, &mut untaken).await {
        Err(e) if ended(&e) => Ok(Stopped::Ended(untaken)),
        quit => quit.map(Stopped::Quit),
    }
}

/// [`converse`] until the human quits: the session is still held then. The
/// conversation's end is [`SessionError::Closed`], with the line the human
/// typed as it came in `untaken` ([`Stopped::Ended`]).
async fn prompting(
    session: &Session,
    ui: &TermUi,
    prompt: &Prompt,
    first: Option<String>,
    untaken: &mut Option<String>,
) -> anyhow::Result<Hold> {
    let mut questions = anvil::questions(session).await?;
    let mut go_on = match first {
        Some(p) => handle(session, ui, &p).await?,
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
        // No turn starts while the prompt is open, or while a quit is
        // decided; the terminal is the prompt's (an approval ask waits for
        // it to return).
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
                    send(session, hold, stamps).await?;
                    continue;
                }
            }
        } else {
            let lost = session
                .with(|rt| Box::pin(async move { before_quitting(rt).await }))
                .await?;
            match guard.quit(lost) {
                Some(lost) => ui.warn(&lost),
                None => return Ok(hold),
            }
        }
        let line = read(prompt, ui).await?;
        *untaken = match &line {
            Ok(line) => Some(line.clone()),
            Err(ReadlineError::Eof) => Some(String::new()),
            Err(_) => None,
        };
        // Ctrl+D asks to quit: still held, so whether it may is decided
        // before anything that waits can start.
        if matches!(line, Err(ReadlineError::Eof)) {
            held = Some(hold);
        } else {
            drop(hold);
        }
        go_on = match line {
            Ok(line) if line.trim().is_empty() => true,
            Ok(line) => {
                prompt.remember(&line);
                // What arrived while the prompt was open came first.
                session.idle().await;
                let go_on = handle(session, ui, &line).await?;
                *untaken = None;
                go_on
            }
            Err(ReadlineError::Interrupted) => true,
            Err(ReadlineError::Eof) => false,
            Err(e) => return Err(e.into()),
        };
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
/// `pane`: the prompt is the TUI's pane (`ui = "tui"`).
pub(crate) async fn repl(
    session: &Session,
    ui: &Arc<TermUi>,
    first: Option<String>,
    sandbox: Option<Sandbox>,
    pane: bool,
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
    let prompt = Prompt::open(&ui.term, history.as_deref(), pane)?;
    if matches!(prompt, Prompt::Pane(_)) {
        prompt.commands(commands(session).await);
    }
    let stopped = match history {
        Some(_) => converse(session, ui, &prompt, first).await,
        None => Ok(Stopped::Ended(None)),
    };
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
