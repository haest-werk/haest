//! The pane's state, and what changes it: what the renderer hands over, the
//! prompt's requests, and the keys (`keys.rs`). It draws on a [`Screen`],
//! so the tests run it on ratatui's `TestBackend`; `drive.rs` runs it on
//! the terminal.

use std::{collections::VecDeque, io, path::PathBuf, time::Instant};

use tokio::sync::{mpsc::UnboundedReceiver, oneshot};

use super::{
    answer::Answer,
    composer::Composer,
    handle::Handoff,
    inline::Inline,
    pane::{self, Entry, Pane},
    screen::Screen,
    status::StatusRow,
    transcript,
};
use crate::{
    markdown::Line,
    render::{self, Tone},
};

/// What the human gave the prompt, as rustyline says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    Line(String),
    /// Ctrl+C at the prompt.
    Interrupted,
    /// Ctrl+D on an empty line.
    Eof,
}

/// What the prompt asks of the pane.
pub(super) enum Request {
    /// The next line typed.
    Read(oneshot::Sender<Typed>),
    /// The slash commands Tab completes.
    Commands(Vec<String>),
    /// A line for the history.
    Remember(String),
    /// The history into this file.
    Save(PathBuf),
}

/// The terminal's own question asked in the pane: an approval, or an ANVIL
/// question.
pub(super) struct Asking {
    /// The question's last line, where the answer is typed.
    pub prompt: String,
    pub typed: String,
    reply: Reply,
    /// When the question was first drawn: a key or a paste read before it
    /// was typed ahead and is dropped (`App::ask_key`, `App::paste`), so it
    /// answers nothing.
    shown: Option<Instant>,
    /// What is typed to it never shows (an ANVIL `secret`), as the line
    /// prompt turns the terminal's echo off for it: known as it is asked,
    /// so not even its first draw shows a key.
    hidden: bool,
    /// How it is drawn: an approval as a warning, `/theme`'s plain.
    tone: Tone,
}

impl Asking {
    /// What was read from the terminal `at` was typed to the question
    /// drawn.
    pub(super) fn heard(&self, at: Instant) -> bool {
        self.shown.is_some_and(|shown| at >= shown)
    }

    /// Its row as the screen shows it: the question's last line, and what
    /// was typed to it unless that is hidden.
    fn row(&self) -> Line {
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

pub(super) struct App<S: Screen> {
    pub(super) inline: Inline<S>,
    pub(super) composer: Composer,
    status: StatusRow,
    answer: Answer,
    pub(super) asking: Option<Asking>,
    /// The prompt waits for a line.
    reading: Option<oneshot::Sender<Typed>>,
    /// What was typed while it did not, oldest first.
    pub(super) typed: VecDeque<Typed>,
    /// haest exits now: told once the pane has left ([`Handoff::Leave`]).
    leaving: Option<std::sync::mpsc::SyncSender<()>>,
    /// The whole of the last tool output a block cut: what Ctrl+O shows.
    cut: Option<Vec<Line>>,
}

impl<S: Screen> App<S> {
    /// The pane on `inline`; the answer drawn as markdown (`markdown`) or
    /// as plain text.
    pub(super) fn new(inline: Inline<S>, composer: Composer, markdown: bool) -> Self {
        Self {
            inline,
            composer,
            status: StatusRow::default(),
            answer: Answer::new(markdown),
            asking: None,
            reading: None,
            typed: VecDeque::new(),
            leaving: None,
            cut: None,
        }
    }

    /// What the renderer handed over.
    pub(super) fn receive(&mut self, handoff: Handoff) -> io::Result<()> {
        match handoff {
            Handoff::Line(tone, text) => self.inline.insert(&transcript::line(tone, &text)),
            Handoff::Block(block) => {
                if block.whole.is_some() {
                    self.cut = block.whole;
                }
                self.inline.insert(&block.rows)
            }
            Handoff::Answer(text) => {
                let rows = self.answer.push(&text, self.inline.width()?);
                self.inline.insert(&rows)
            }
            Handoff::AnswerEnd => self.answer_end(),
            Handoff::Ask {
                question,
                hidden,
                tone,
            } => self.asked(&question, hidden, tone),
            Handoff::Reply(to) => {
                self.reply_to(to);
                Ok(())
            }
            Handoff::AskOver => match self.asking.take() {
                Some(asking) => self.inline.insert(&[asking.row()]),
                None => Ok(()),
            },
            Handoff::Status(row) => {
                self.status = row;
                Ok(())
            }
            Handoff::Leave(left) => {
                self.leaving = Some(left);
                Ok(())
            }
        }
    }

    /// The terminal asks `question` in `tone` (`hidden`: what is typed to
    /// it never shows): what it asks goes above, whole; its last line stays
    /// in the pane for the answer.
    fn asked(&mut self, question: &str, hidden: bool, tone: Tone) -> io::Result<()> {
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
    fn reply_to(&mut self, to: oneshot::Sender<Option<String>>) {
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

    /// Ctrl+O: the whole of the last tool output a block cut goes into the
    /// transcript, as `/expand` puts it there; a line that says so when
    /// none was.
    pub(super) fn expand(&mut self) -> io::Result<()> {
        match &self.cut {
            Some(whole) => self.inline.insert(whole),
            None => self
                .inline
                .insert(&transcript::line(Tone::Dim, render::NOTHING_CUT)),
        }
    }

    /// What the pane holds of the answer goes into the transcript.
    pub(super) fn answer_end(&mut self) -> io::Result<()> {
        let rows = self.answer.finish(self.inline.width()?);
        self.inline.insert(&rows)
    }

    /// haest exits now ([`Handoff::Leave`] came): the pane is to leave.
    pub(super) fn leaving(&self) -> bool {
        self.leaving.is_some()
    }

    /// The pane leaves the screen: first what the renderer sent it that
    /// it has not taken (`rest`), then what it holds of the answer, into
    /// the transcript; its rows blanked. The row they began at now, under
    /// what went into the transcript: where the restore blanks from.
    pub(super) fn leave(&mut self, rest: &mut UnboundedReceiver<Handoff>) -> io::Result<u16> {
        while let Ok(handoff) = rest.try_recv() {
            self.receive(handoff)?;
        }
        self.answer_end()?;
        self.inline.leave()?;
        Ok(self.inline.area().y)
    }

    /// The pane has left and the terminal is restored: an exit waiting on
    /// it goes on.
    pub(super) fn left(&mut self) {
        if let Some(left) = self.leaving.take() {
            let _ = left.send(());
        }
    }

    /// A request from the prompt.
    pub(super) fn request(&mut self, request: Request) -> io::Result<()> {
        match request {
            Request::Read(tx) => match self.typed.pop_front() {
                Some(typed) => return self.give(tx, typed),
                None => self.reading = Some(tx),
            },
            Request::Commands(commands) => self.composer.set_commands(commands),
            Request::Remember(line) => self.composer.remember(&line),
            Request::Save(file) => self.composer.save(&file),
        }
        Ok(())
    }

    /// The prompt waits for a line.
    pub(super) fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// `typed` for the prompt now, or kept until it reads.
    pub(super) fn typed(&mut self, typed: Typed) -> io::Result<()> {
        match self.reading.take() {
            Some(tx) => self.give(tx, typed),
            None => {
                self.typed.push_back(typed);
                Ok(())
            }
        }
    }

    /// `typed` to the prompt waiting on `tx` (the renderer draws a line
    /// into the transcript once the prompt has it, as the human's turn).
    fn give(&mut self, tx: oneshot::Sender<Typed>, typed: Typed) -> io::Result<()> {
        if let Err(typed) = tx.send(typed) {
            // Nobody reads it now: it waits for the next read.
            self.typed.push_front(typed);
        }
        Ok(())
    }

    /// The answer to the approval asked, given: to its prompter, or kept
    /// until it waits.
    pub(super) fn reply(&mut self, answer: Option<String>) {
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
    pub(super) fn replied(&self) -> bool {
        self.asking
            .as_ref()
            .is_some_and(|a| matches!(a.reply, Reply::Given(_)))
    }

    /// A turn runs: the status row's clock moves.
    pub(super) fn ticking(&self) -> bool {
        self.status.ticking()
    }

    /// The pane drawn as of `now`, each part measured once at the screen's
    /// width.
    pub(super) fn draw(&mut self, now: Instant) -> io::Result<()> {
        let width = self.inline.width()?;
        let open = self.answer.open(width).unwrap_or_default();
        let pane = Pane {
            open: transcript::rows(&open, width),
            activity: self.status.activity(now, self.typed.len(), width),
            footer: self.status.footer(pane::edge(width)),
            entry: match &self.asking {
                Some(asking) => Entry::Ask(transcript::rows(&[asking.row()], width)),
                None => Entry::Composer(self.composer.layout(width)),
            },
            completions: match &self.asking {
                Some(_) => Vec::new(),
                None => self.composer.completions(),
            },
        };
        let height = pane.height(self.inline.max_height());
        self.inline.draw(height, |buf| pane.render(buf))?;
        if let Some(asking) = &mut self.asking {
            asking.shown.get_or_insert_with(Instant::now);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod tests;
