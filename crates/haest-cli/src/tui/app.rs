//! The pane's state, and what changes it: what the renderer hands over, the
//! prompt's requests, and the keys (`keys.rs`). It draws on a [`Screen`],
//! so the tests run it on ratatui's `TestBackend`; `drive.rs` runs it on
//! the terminal.

mod asking;

use std::{collections::VecDeque, io, path::PathBuf, time::Instant};

use haest::wire::GivenBack;

use tokio::sync::{
    mpsc::{UnboundedReceiver, UnboundedSender},
    oneshot,
};

pub(super) use self::asking::Asking;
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
    /// The read waiting on this receiver is withdrawn (a turn started by
    /// itself, `wake_on_arrival`): keys go on as during any turn, and a
    /// line it was given that the prompt never took is the next read's,
    /// or, the human having stopped since, back in the composer.
    WithdrawRead(oneshot::Receiver<Typed>),
    /// Text the conversation gave back unread, sent from this prompt as its
    /// `sent`th turn: into the composer in the order sent, never run (the
    /// human stopped first).
    GiveBack { sent: u64, text: String },
    /// From now on a line typed while no read waits (a turn runs) goes
    /// here at once, unless it is a slash command or something typed before
    /// it waits for the read (T68): the REPL sends it to the conversation,
    /// to join the turn at its next step.
    SendAtOnce(UnboundedSender<String>),
    /// The slash commands Tab completes.
    Commands(Vec<String>),
    /// A line for the history.
    Remember(String),
    /// The history into this file.
    Save(PathBuf),
}

pub(super) struct App<S: Screen> {
    pub(super) inline: Inline<S>,
    pub(super) composer: Composer,
    status: StatusRow,
    answer: Answer,
    pub(super) asking: Option<Asking>,
    /// The prompt waits for a line.
    reading: Option<oneshot::Sender<Typed>>,
    /// What was typed while it did not and was not sent at once
    /// ([`Request::SendAtOnce`]): a slash command, Ctrl+D, a line while
    /// no turn runs or when nothing takes lines at once (`haest attach`,
    /// whose prompt reads through its turns), and every line typed behind
    /// one of those, oldest first. The prompt's next reads get it.
    pub(super) typed: VecDeque<Typed>,
    /// Where a line typed while no read waits goes at once, once the REPL
    /// asked ([`Request::SendAtOnce`]).
    at_once: Option<UnboundedSender<String>>,
    /// How many times the human stopped ([`Self::typed_back`]), and how
    /// many it was when the prompt last asked to read: a line that read
    /// was given before a stop since goes back with the lines the stop
    /// gave back ([`Request::WithdrawRead`]), never to the next read. Not
    /// `TermUi::stops_asked`: that one counts once the stop's SIGINT
    /// reaches its watch, after this thread may have handled a withdrawn
    /// read, so the pane counts its own as it gives the lines back.
    stops: u64,
    read_at: u64,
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
            at_once: None,
            stops: 0,
            read_at: 0,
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
            Request::Read(tx) => {
                self.read_at = self.stops;
                match self.typed.pop_front() {
                    Some(typed) => return self.give(tx, typed),
                    None => self.reading = Some(tx),
                }
            }
            Request::WithdrawRead(mut rx) => {
                self.reading = None;
                match rx.try_recv() {
                    // Given before the stop: back where the human types,
                    // in front of what that stop gave back (typed after).
                    Ok(Typed::Line(line)) if self.read_at != self.stops => {
                        self.composer.put_back(&line);
                    }
                    Ok(typed) => self.typed.push_front(typed),
                    Err(_) => {}
                }
            }
            Request::GiveBack { sent, text } => self.composer.give_back(sent, &text),
            Request::SendAtOnce(to) => self.at_once = Some(to),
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

    /// `typed` for the prompt now; while it does not read, a line sent at
    /// once ([`Self::send_at_once`]), anything else kept until it reads.
    pub(super) fn typed(&mut self, typed: Typed) -> io::Result<()> {
        if let Some(tx) = self.reading.take() {
            return self.give(tx, typed);
        }
        let kept = match typed {
            Typed::Line(line) => match self.send_at_once(line) {
                Ok(()) => return Ok(()),
                Err(line) => Typed::Line(line),
            },
            other => other,
        };
        self.typed.push_back(kept);
        Ok(())
    }

    /// `line`, typed while no read waits, to where lines go at once
    /// ([`Request::SendAtOnce`]) while a turn runs, and into the history
    /// as a line read is; back when no turn runs (the prompt has not
    /// opened, a question is asked, a quit is decided: the line waits
    /// for the read, as before), when it is not a message (blank, or a
    /// slash command, which runs between turns: never text for the
    /// model), when something typed before it is kept (it runs after
    /// that, never ahead: a line after `/clear` is not read in the
    /// context `/clear` wipes) or nothing takes it.
    fn send_at_once(&mut self, line: String) -> Result<(), String> {
        let message = !line.trim().is_empty() && !line.trim_start().starts_with('/');
        match &self.at_once {
            Some(to) if message && self.typed.is_empty() && self.ticking() => {
                self.composer.remember(&line);
                to.send(line).map_err(|lost| lost.0)
            }
            _ => Err(line),
        }
    }

    /// The lines typed while the prompt did not read, never sent, go back
    /// into the composer, oldest first, in front of what is written now:
    /// none of them runs. What else waits (a Ctrl+D) stays.
    pub(super) fn typed_back(&mut self) {
        self.stops += 1;
        let mut lines = Vec::new();
        self.typed.retain(|typed| match typed {
            Typed::Line(line) => {
                if !line.trim().is_empty() {
                    lines.push(line.clone());
                }
                false
            }
            Typed::Interrupted | Typed::Eof => true,
        });
        self.composer.put_back(&lines.join(GivenBack::BETWEEN));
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
            queued: self.status.queued(
                self.typed.iter().filter_map(|t| match t {
                    Typed::Line(line) => Some(line.as_str()),
                    Typed::Interrupted | Typed::Eof => None,
                }),
                width,
            ),
            activity: self.status.activity(now, width),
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
