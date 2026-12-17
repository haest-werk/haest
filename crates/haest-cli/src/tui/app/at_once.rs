//! What the pane hands the REPL at once while a turn runs (T68): the lines
//! typed, and every interrupt (Ctrl+C, Esc, a hang-up), on one channel, so
//! an interrupt reaches the conversation after the lines typed before it.

use super::{App, Screen};
use crate::tui::keys::Act;

/// What the pane hands the REPL at once while a turn runs
/// ([`Request::SendAtOnce`](super::Request::SendAtOnce)), in the order the
/// keys came.
#[derive(Debug)]
pub(in crate::tui) enum AtOnce {
    /// A line for the conversation, to join the running turn.
    Line(String),
    /// The human interrupted what runs (Ctrl+C, Esc), or the terminal
    /// hung up: raised as the terminal's SIGINT once every line before it
    /// is sent (`Steered::recv`).
    Interrupt,
}

impl<S: Screen> App<S> {
    /// `line`, typed while no read waits, to where lines go at once
    /// ([`Request::SendAtOnce`](super::Request::SendAtOnce)) while a turn
    /// runs, and into the history as a line read is; back when no turn
    /// runs (the prompt has not opened, a question is asked, a quit is
    /// decided: the line waits for the read, as before), when it is not a
    /// message (blank, or a slash command, which runs between turns: never
    /// text for the model), when something typed before it is kept (it
    /// runs after that, never ahead: a line after `/clear` is not read in
    /// the context `/clear` wipes) or nothing takes it.
    pub(super) fn send_at_once(&mut self, line: String) -> Result<(), String> {
        let message = !line.trim().is_empty() && !line.trim_start().starts_with('/');
        match &self.at_once {
            Some(to) if message && self.typed.is_empty() && self.ticking() => {
                self.composer.remember(&line);
                to.send(AtOnce::Line(line.clone())).map_err(|_gone| line)
            }
            _ => Err(line),
        }
    }

    /// The interrupt (Ctrl+C, Esc, a hang-up while something runs): it
    /// goes where lines go at once, behind those sent before it, so the
    /// conversation holds each of them when it stops the turn and gives
    /// them back unread (T57). Raised here instead, it could reach the
    /// conversation first, and a line it got after the stop would run as a
    /// turn of its own. [`Act::Interrupt`] (the caller raises it) when
    /// nothing takes it.
    pub(in crate::tui) fn interrupt(&self) -> Act {
        match &self.at_once {
            Some(to) if to.send(AtOnce::Interrupt).is_ok() => Act::Nothing,
            _ => Act::Interrupt,
        }
    }
}
