//! Approval asks on the terminal. With no terminal to ask on, an ask is a deny
//! that says why, on stderr: stdin must be a terminal, and so must stderr,
//! where the question shows (with --json it is a line on stdout, which must
//! not be a regular file). The terminal has one reader at a time: asks
//! from main and from subagents take turns. One raised while the REPL
//! prompt is open is asked at once where the prompt gives way to it
//! (`wake_on_arrival`, PLAN D93), else waits for Enter there (announced
//! above the prompt). With the TUI's pane up the answer is typed in the
//! pane, which reads the terminal. Driven over stdio, the parent answers
//! them instead ([`CliPrompter::Session`]); at a terminal with peers that
//! may answer (a `command` control socket or broker link), both are asked
//! and the first answer wins ([`CliPrompter::Shared`]). `haest attach`
//! asks the session's approvals the same way ([`at_the_terminal`]).

mod question;
mod shown;
#[cfg(test)]
pub(crate) mod too_long;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use haest::{
    mods::{__private::shown::About, ApprovalAnswer, ApprovalRequest, Prompter},
    runtime::Ui,
    session::{OpenAsk, SessionPrompter},
};

use self::question::{question, waits};
use self::shown::allowed;
pub(crate) use self::shown::{Screen, about};
use crate::{
    ask::NoTerminal,
    render::Asked,
    term::{Answering, Reader, Term, TermUi},
};

pub(crate) struct TermPrompter {
    ui: Arc<TermUi>,
    /// Can a human answer here ([`crate::ask::interactive`]).
    interactive: Result<(), NoTerminal>,
}

impl TermPrompter {
    pub(crate) fn new(ui: Arc<TermUi>, interactive: Result<(), NoTerminal>) -> Self {
        Self { ui, interactive }
    }
}

/// y / yes, a / always; anything else (an empty line included) is no.
fn answer(line: Option<&str>) -> ApprovalAnswer {
    match line.map(|l| l.trim().to_ascii_lowercase()).as_deref() {
        Some("y" | "yes") => ApprovalAnswer::Allow,
        Some("a" | "always") => ApprovalAnswer::AllowAlways,
        _ => ApprovalAnswer::Deny,
    }
}

impl TermPrompter {
    /// Asks `req` on the terminal. `approval`: the number the same ask has
    /// on the session's stream, when peers are asked too (the question's
    /// frame names it, so a peer knows the two are one ask).
    async fn ask(&self, req: &ApprovalRequest, approval: Option<u64>) -> ApprovalAnswer {
        if let Err(why) = self.interactive {
            // As the question, it fits the terminal as it is when drawn.
            let line = denied(req, why, Screen::of_stderr().cols());
            self.ui.refused(&line);
            return ApprovalAnswer::Deny;
        }
        let ui = &self.ui;
        let hidden = false;
        let ask = |question: &str, asked| ui.ask(question, approval, asked, hidden);
        at_the_terminal(&ui.reader, &ui.term, req, |text| ui.info(text), ask).await
    }
}

/// `req` asked on `term`, once the terminal is free for it (`reader`; where
/// it waits, `say` says so): `ask` draws the question, and the line typed
/// to it once it is on the screen answers it (`ask.rs`). Denied when it
/// never shows. The one way an approval is asked at a terminal, in one
/// process and at `haest attach`.
pub(crate) async fn at_the_terminal<'a>(
    reader: &Reader,
    term: &'a Mutex<Term>,
    req: &ApprovalRequest,
    say: impl Fn(&str),
    ask: impl FnOnce(&str, Asked) -> Answering<'a>,
) -> ApprovalAnswer {
    // The line that says it waits, as the question, fits the terminal this
    // process draws on (at haest attach, attach's own), as it is when drawn.
    let said = |when: &str| say(&waiting(req, when, Screen::of_stderr().cols()));
    let _terminal = reader.for_ask(term, said).await;
    // Nothing else reaches the screen until it is answered, or given up
    // (the read dropped: the guard lets go then too).
    let mut answering = ask(&question(req, Screen::of_stderr()), waits(req));
    // Only what is typed once the question is on the screen answers it.
    if !answering.drawn().await {
        return ApprovalAnswer::Deny;
    }
    let line = answering.read().await;
    answering.answered(line.as_deref());
    answer(line.as_deref())
}

#[async_trait]
impl Prompter for TermPrompter {
    async fn prompt(&self, req: &ApprovalRequest) -> ApprovalAnswer {
        self.ask(req, None).await
    }

    fn auto_approved(&self, req: &ApprovalRequest) {
        self.ui.info(&allowed(req, Screen::of_stderr().cols()));
    }
}

/// The line that denies `req`, with no terminal to ask on (`why`), as
/// [`about`] draws it for a terminal `cols` wide.
fn denied(req: &ApprovalRequest, why: NoTerminal, cols: usize) -> String {
    let tail = format!(" -- approval needed and {why} (--approvals=false turns approvals off).");
    let line = About {
        lead: "Denied ",
        mid: ": ",
        tail: &tail,
    };
    about(req, &line, cols)
}

/// The line that says `req` waits for the terminal, asked `when` its
/// reader says ([`Reader::for_ask`]), as [`about`] draws it for a terminal
/// `cols` wide.
fn waiting(req: &ApprovalRequest, when: &str, cols: usize) -> String {
    let tail = format!(" -- {when}.");
    let line = About {
        lead: "Waiting to ask you about ",
        mid: ": ",
        tail: &tail,
    };
    about(req, &line, cols)
}

/// Who answers approval asks: the human at the terminal, the parent that
/// drives haest over stdio (each ask an `approval_ask` frame), or both.
pub(crate) enum CliPrompter {
    Term(TermPrompter),
    Session(SessionPrompter),
    /// At a terminal whose peers may answer too (a `command` control socket
    /// or broker link): each ask goes to both, and the first answer wins
    /// ([`first_answer`]).
    Shared(TermPrompter, SessionPrompter),
}

/// The first answer to `open`, a peer's or `terminal`'s, which asks the same
/// on the terminal. The other side's question is withdrawn: a peer's answer
/// drops the terminal's read (it stops waiting, and the line it showed
/// ends); the terminal's answer is said on the stream, so peers drop theirs.
async fn first_answer(
    mut open: OpenAsk,
    terminal: impl Future<Output = ApprovalAnswer>,
) -> ApprovalAnswer {
    tokio::select! {
        answer = open.peer_answer() => answer,
        answer = terminal => open.answered_at_terminal(answer),
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl Prompter for CliPrompter {
    async fn prompt(&self, req: &ApprovalRequest) -> ApprovalAnswer {
        match self {
            Self::Term(p) => p.prompt(req).await,
            Self::Session(p) => p.prompt(req).await,
            Self::Shared(term, peers) => {
                let open = peers.open(req);
                let approval = open.ask();
                first_answer(open, term.ask(req, Some(approval))).await
            }
        }
    }

    fn auto_approved(&self, req: &ApprovalRequest) {
        match self {
            Self::Term(p) => p.auto_approved(req),
            // The peers read the frame; the terminal shows it as its line.
            Self::Session(p) | Self::Shared(_, p) => p.auto_approved(req),
        }
    }
}

#[cfg(test)]
mod tests;
