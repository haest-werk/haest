//! The terminal's own question asked in the pane: its last line kept in the
//! pane for the answer, and the answer to its prompter, now or once it
//! waits.

use std::{io, time::Instant};

use tokio::sync::oneshot;

use super::{App, Screen, transcript};
use crate::{ask, markdown::Line, render::Tone};

/// The terminal's own question asked in the pane: an approval, or an ANVIL
/// question.
pub(in crate::tui) struct Asking {
    /// The question's last line, where the answer is typed.
    pub prompt: String,
    pub typed: String,
    reply: Reply,
    /// When the question was first drawn: a key or a paste read before
    /// [`ask::GRACE`] after it was typed ahead and is dropped (`App::ask_key`,
    /// `App::paste`), so it answers nothing.
    pub(super) shown: Option<Instant>,
    /// What is typed to it never shows (an ANVIL `secret`), as the line
    /// prompt turns the terminal's echo off for it: known as it is asked,
    /// so not even its first draw shows a key.
    hidden: bool,
    /// How it is drawn: an approval as a warning, `/theme`'s plain.
    tone: Tone,
}

impl Asking {
    /// What was read from the terminal `at` was typed to the question
    /// drawn ([`ask::heard`]).
    pub(in crate::tui) fn heard(&self, at: Instant) -> bool {
        self.shown.is_some_and(|shown| ask::heard(shown, at))
    }

    /// Its row as the screen shows it: the question's last line, and what
    /// was typed to it unless that is hidden.
    pub(super) fn row(&self) -> Line {
        let typed = if self.hidden { "" } else { &self.typed };
        transcript::answered(&self.prompt, typed, self.tone)
    }
}

/// Where an approval's answer stands.
enum Reply {
    /// Not given yet; where it goes once it is (None until its prompter
    /// waits for it).
    Waiting(Option<oneshot::Sender<Option<String>>>),
    /// Given, for a prompter that waits for it later.
    Given(Option<String>),
}

impl<S: Screen> App<S> {
    /// The terminal asks `question` in `tone` (`hidden`: what is typed to
    /// it never shows): what it asks goes above, whole; its last line stays
    /// in the pane for the answer.
    pub(super) fn asked(&mut self, question: &str, hidden: bool, tone: Tone) -> io::Result<()> {
        let (above, prompt) = question.rsplit_once('\n').unwrap_or(("", question));
        if !above.is_empty() {
            self.inline.insert(&transcript::line(tone, above))?;
        }
        self.asking = Some(Asking {
            prompt: prompt.to_owned(),
            typed: String::new(),
            reply: Reply::Waiting(None),
            shown: None,
            hidden,
            tone,
        });
        Ok(())
    }

    /// The question's answer goes to `to`: now, if it was given already.
    pub(super) fn reply_to(&mut self, to: oneshot::Sender<Option<String>>) {
        match &mut self.asking {
            Some(Asking {
                reply: Reply::Given(given),
                ..
            }) => {
                let _ = to.send(given.clone());
            }
            Some(asking) => asking.reply = Reply::Waiting(Some(to)),
            // Nothing asked: no answer comes.
            None => drop(to),
        }
    }

    /// The answer to the approval asked, given: to its prompter, or kept
    /// until it waits.
    pub(in crate::tui) fn reply(&mut self, answer: Option<String>) {
        let Some(asking) = &mut self.asking else {
            return;
        };
        // The first answer stands.
        let Reply::Waiting(waiting) = &mut asking.reply else {
            return;
        };
        if let Some(tx) = waiting.take() {
            let _ = tx.send(answer.clone());
        }
        asking.reply = Reply::Given(answer);
    }

    /// The approval asked was answered: its keys do nothing more.
    pub(in crate::tui) fn replied(&self) -> bool {
        self.asking
            .as_ref()
            .is_some_and(|a| matches!(a.reply, Reply::Given(_)))
    }
}
