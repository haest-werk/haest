//! What a key does in the pane. Enter gives the composer's text to the
//! prompt (while a turn runs, sends it to the conversation at once, or
//! keeps a slash command until the prompt reads, `App::typed`); Ctrl+C
//! and Ctrl+D mean what they mean at the line prompt, and Esc stops a turn
//! as Ctrl+C does; an approval asked
//! takes its answer as the line prompt does, a word and Enter. Ctrl+O
//! shows the last tool output a block cut, whole, as `/expand` does.

use std::{io, time::Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::{
    app::{App, Typed},
    screen::Screen,
};

/// What the terminal does about a key, beyond the pane.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Act {
    Nothing,
    /// Ctrl+C while a turn or a command runs, or an approval waits, and Esc
    /// while a turn or a command runs: the interrupt the terminal sends in
    /// line mode (`run.rs` acts on it). Only where no lines go at once:
    /// there it goes behind them (`App::interrupt`).
    Interrupt,
    /// Ctrl+Z, anywhere: haest stops as it does in line mode, the pane off
    /// the screen meanwhile (`drive.rs`).
    Stop,
}

impl<S: Screen> App<S> {
    /// `key`, read from the terminal `at`.
    pub(super) fn key(&mut self, key: KeyEvent, at: Instant) -> io::Result<Act> {
        if key.kind == KeyEventKind::Release {
            return Ok(Act::Nothing);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('z') {
            return Ok(Act::Stop);
        }
        let stops = ctrl && key.code == KeyCode::Char('c')
            || key.code == KeyCode::Esc && self.asking.is_none();
        if stops && self.busy() {
            // The human stops everything: what they typed meanwhile never
            // runs, it goes back where they type (T57).
            self.typed_back();
            return Ok(self.interrupt());
        }
        if ctrl && key.code == KeyCode::Char('c') {
            // At the prompt: the line is dropped, as rustyline drops it.
            self.composer.take();
            self.typed(Typed::Interrupted)?;
            return Ok(Act::Nothing);
        }
        // Whenever: while a turn runs, a question waits or the human types.
        if ctrl && key.code == KeyCode::Char('o') {
            self.expand()?;
            return Ok(Act::Nothing);
        }
        if self.asking.is_some() {
            self.ask_key(key, at);
            return Ok(Act::Nothing);
        }
        let newline = key
            .modifiers
            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('d') if ctrl => {
                if self.composer.is_empty() {
                    self.typed(Typed::Eof)?;
                } else {
                    self.composer.delete();
                }
            }
            KeyCode::Enter if !newline => {
                let line = self.composer.take();
                // A blank line is news only to a prompt that waits: kept,
                // it would hold back every line typed after it.
                if !line.trim().is_empty() || self.reading() {
                    self.typed(Typed::Line(line))?;
                }
            }
            _ => self.composer.edit(key),
        }
        Ok(Act::Nothing)
    }

    /// Something runs that Ctrl+C stops: a turn or a command (nothing
    /// reads a line), or an approval waits.
    fn busy(&self) -> bool {
        self.asking.is_some() || !self.reading()
    }

    /// The terminal is gone: nobody can see the pane or answer it. An
    /// approval asked gets no answer (refused, as at a line prompt whose
    /// terminal closed), and what runs is stopped as Ctrl+C stops it. The
    /// pane then ends, and the prompt reads the end of its input.
    pub(super) fn lost(&mut self) -> Act {
        // Behind a line sent at once just before, as Ctrl+C goes.
        let act = if self.busy() {
            self.interrupt()
        } else {
            Act::Nothing
        };
        self.reply(None);
        act
    }

    /// A key while a question (an approval, an ANVIL question) is asked:
    /// the answer typed, then Enter; Esc and Ctrl+D give no answer (as
    /// Ctrl+D at the line prompt: a y typed before it is no yes,
    /// RS-INT-11), so an approval is denied and ANVIL's questions are left.
    /// One read before the question could be read answers nothing (PLAN
    /// D79, [`crate::ask::heard`]): a line typed ahead while the turn ran, its
    /// Enter too, or keys on their way as it came up, are not a yes.
    fn ask_key(&mut self, key: KeyEvent, at: Instant) {
        if self.replied() {
            return;
        }
        let Some(asking) = self.asking.as_mut().filter(|a| a.heard(at)) else {
            return;
        };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let answer = match key.code {
            KeyCode::Enter => Some(format!("{}\n", asking.typed)),
            // Both mean leave: what was typed answers nothing. An empty
            // line instead would give an ANVIL question its defaults.
            KeyCode::Esc => return self.reply(None),
            KeyCode::Char('d') if ctrl => return self.reply(None),
            KeyCode::Char('u') if ctrl => {
                asking.typed.clear();
                None
            }
            KeyCode::Backspace => {
                asking.typed.pop();
                None
            }
            KeyCode::Char(c) if !ctrl => {
                asking.typed.push(c);
                None
            }
            _ => None,
        };
        if let Some(answer) = answer {
            self.reply(Some(answer));
        }
    }

    /// Text pasted (read from the terminal `at`): into the composer as
    /// typed, or the first line of it into the approval's answer, once the
    /// question showed.
    pub(super) fn paste(&mut self, text: &str, at: Instant) {
        let replied = self.replied();
        match &mut self.asking {
            Some(asking) if !replied && asking.heard(at) => {
                let line = text.lines().next().unwrap_or_default();
                asking.typed.push_str(line);
            }
            Some(_) => {}
            None => self.composer.insert(text),
        }
    }
}
