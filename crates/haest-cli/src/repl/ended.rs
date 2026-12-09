//! The conversation ended under the prompt: said at once
//! ([`say_the_end`]), and the sandbox stays the human's until they leave
//! ([`after_the_end`]).

use std::sync::Arc;

use haest::{
    runtime::{REAL_FS, Sandbox},
    wire::Level,
};
use rustyline::error::ReadlineError;

use super::{
    quit::{QuitGuard, drops},
    read,
};
use crate::{prompt::Prompt, term::TermUi};

/// What the prompt says the moment the conversation ends under it, without
/// waiting for Enter: that it ended, and what leaving would drop.
pub(super) async fn say_the_end(ui: Arc<TermUi>, sandbox: Option<Sandbox>) {
    const ENDED: &str = "The conversation has ended: haest takes no more turns.";
    ui.shown().await;
    let lost = match &sandbox {
        Some(sandbox) => sandbox.unapplied().await,
        None => None,
    };
    let text = match lost {
        Some(lost) => format!("{ENDED}\n{lost}\n/apply them before you leave."),
        None => format!("{ENDED} Press Enter to leave."),
    };
    ui.tell_after_the_end(Level::Warning, &text).await;
}

/// The conversation has ended under the prompt: haest takes no more turns,
/// but the sandbox is haest's until it exits, so /changes and /apply still
/// work. Every other line, and Ctrl+D, leaves, held back once while that
/// would drop changes ([`QuitGuard`]). `line` was typed as it ended.
pub(super) async fn after_the_end(
    ui: &TermUi,
    prompt: &Prompt,
    sandbox: Option<&Sandbox>,
    mut line: Option<String>,
) -> anyhow::Result<()> {
    let mut guard = QuitGuard::default();
    loop {
        let read = match line.take() {
            Some(line) => Ok(line),
            None => read(prompt, ui, || {}).await?,
        };
        let typed = match read {
            Ok(typed) => typed,
            Err(ReadlineError::Interrupted) => {
                guard.went_on();
                continue;
            }
            Err(ReadlineError::Eof) => String::new(),
            Err(e) => return Err(e.into()),
        };
        let command = typed.split_whitespace().next().unwrap_or_default();
        let said = match (command, sandbox) {
            ("/changes", Some(sandbox)) => Some((Level::Info, sandbox.changes().await)),
            ("/apply", Some(sandbox)) => match sandbox.apply().await {
                (text, true) => Some((Level::Warning, text)),
                (text, false) => Some((Level::Info, text)),
            },
            ("/changes" | "/apply", None) => Some((Level::Info, REAL_FS.to_string())),
            _ => None,
        };
        if let Some((level, text)) = said {
            prompt.remember(&typed);
            guard.went_on();
            ui.tell_after_the_end(level, &text).await;
            continue;
        }
        let lost = match sandbox {
            Some(sandbox) => sandbox.unapplied().await,
            None => None,
        };
        match guard.quit(lost.as_deref().map(drops)) {
            Some(lost) => ui.tell_after_the_end(Level::Warning, &lost).await,
            None => return Ok(()),
        }
    }
}
