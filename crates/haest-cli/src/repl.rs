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
mod quit;
mod theme;

use std::sync::Arc;

use haest::{
    runtime::{Sandbox, Slash, Ui},
    session::{Hold, Input, SessionError},
};
use tokio::{sync::watch, task::JoinHandle};
use tokio_util::sync::CancellationToken;

use self::{
    converse::{Stopped, converse},
    ended::{after_the_end, say_the_end},
};
use crate::{
    prompt::Prompt,
    render::{Mascot, Welcome},
    run::{self, Session},
    term::{Runtime, TermUi},
};

/// `text` as the human's turn, after the turns that waited: it is queued
/// while `hold` still holds, then the hold goes, and this returns once the
/// turn ends or the gate refused it (either way the prompt is back). False
/// when the conversation gave it back unread ([`SessionError::Unread`]:
/// the human stopped before a turn read it): the prompt puts it back.
///
/// # Errors
///
/// [`SessionError::Closed`], when the conversation ended.
async fn send(session: &Session, hold: Hold, text: String) -> Result<bool, SessionError> {
    let turn = session.send_input(Input::human(text))?;
    drop(hold);
    Ok(!matches!(turn.await, Err(SessionError::Unread)))
}

/// The terminal's own command: it shows what this terminal drew, so the
/// conversation never hears of it.
const EXPAND: &str = "expand";

/// What `/help` adds of this terminal's own.
const TERMINAL_HELP: &str = "In this terminal: /expand shows the last tool output it cut short, whole (Ctrl+O in the TUI); /theme picks the colors haest draws in, each shown on the spot.";

/// One line the human typed: a slash command runs on the conversation; text
/// goes as the human's turn, after the turns that waited. False = quit.
/// Ctrl+C gives up a command that does not end (a mod's that never answers).
/// `stops`: how many stops the human had asked for
/// ([`TermUi::stops_asked`]) when the line was read. One asked since (the
/// turn that waited for the line ran first) gives the line back unsent, as
/// the stop gives back what
/// the conversation took and did not read. `given`: how many lines went
/// back to the prompt so far, each one's place in the order sent
/// ([`Prompt::give_back`]): one text at a time comes back here, as a turn
/// is sent only once the one before returned, so a count is the order.
async fn handle(
    session: &Session,
    ui: &TermUi,
    prompt: &Prompt,
    line: &str,
    stops: u64,
    given: &mut u64,
) -> anyhow::Result<bool> {
    let mut give_back = |text: &str| {
        prompt.give_back(*given, text);
        *given += 1;
    };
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
    let line = typed.clone();
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let resolved = session.with(move |rt| Box::pin(async move { rt.slash(&line, &stop).await }));
    let Some(outcome) = run::unless_interrupted(&cancel, resolved).await else {
        match given_back_when_stopped(&typed) {
            Some(text) => give_back(text),
            None => ui.warn("Stopped the command."),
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

/// What of `typed` goes back to the prompt when Ctrl+C stopped it on its way
/// to the conversation, before it was sent: all of it when it is text, which
/// nothing ran; nothing when it is a slash command, which may have run part
/// of the way and is said stopped.
fn given_back_when_stopped(typed: &str) -> Option<&str> {
    (!typed.trim_start().starts_with('/')).then_some(typed)
}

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
    let stopped = match history {
        Some(_) => converse(session, sandbox.as_ref(), ui, &prompt, first, wakes).await,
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

#[cfg(test)]
mod tests {
    use super::given_back_when_stopped;

    /// Round 3 UI N2: a text line Ctrl+C caught between the prompt and the
    /// conversation (in `session.with`, before `send`) comes back to the
    /// prompt; it was neither run nor given back, only "Stopped the command."
    #[test]
    fn a_text_line_stopped_on_its_way_goes_back_and_a_command_does_not() {
        assert_eq!(
            given_back_when_stopped("fix the build"),
            Some("fix the build")
        );
        assert_eq!(given_back_when_stopped("  /compact now"), None);
        assert_eq!(given_back_when_stopped("/my-mod-command"), None);
    }
}
