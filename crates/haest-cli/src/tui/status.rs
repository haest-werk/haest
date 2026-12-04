//! The status row, right above the composer: what the running turn does and
//! for how long (the spinner's phases), the inputs that wait, the jobs and
//! subagents that run, what the turn has spent (the cost line), the model,
//! and between turns the key for a new line. It follows the stream's
//! frames; what does not fit the row is left out, the least needed first.

use std::{collections::HashSet, time::Instant};

use haest::{
    LoopEvent, Usage,
    session::{Body, Frame},
    wire::{Outbound, Path},
};
use ratatui_core::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use crate::render::{TurnStatus, cost_line, inert, phase_line};

/// Between two parts of the row.
const BETWEEN: &str = " · ";

/// Between turns: the key for a new line in the composer that every
/// terminal sends, tmux with no extended keys too, where Shift+Enter is
/// Enter (Alt+Enter works too; Shift+Enter where the terminal tells it
/// apart).
const NEWLINE: &str = "Ctrl+J new line";

#[derive(Debug, Clone, Default)]
pub(crate) struct StatusRow {
    /// The renderer's own view of the running turn (the spinner's), as of
    /// the last frame: the row keeps none of its own.
    turn: TurnStatus,
    model: String,
    /// The running turn's spend so far (its model calls), or once it ended,
    /// the whole turn's; None before a turn's first model call ends.
    spent: Option<Usage>,
    /// The conversation's spend, as the last status said.
    usd: Option<f64>,
    /// Inputs that wait for a turn, as the last status said.
    queued: usize,
    jobs: usize,
    /// The subagents running, by their path in the stream.
    agents: HashSet<Path>,
}

impl StatusRow {
    /// `frame` came, and the renderer, having seen it, says the turn is
    /// `turn`: true when the row says something else now.
    pub(crate) fn on(&mut self, frame: &Frame, turn: &TurnStatus) -> bool {
        match &frame.body {
            Body::Loop(ev) if frame.path.is_main() => self.event(ev, turn),
            Body::Wire(Outbound::Status(s)) if frame.path.is_main() => {
                let model = inert(&s.model_spec).into_owned();
                let next = (s.queued, s.usd, model);
                let was = (self.queued, self.usd, std::mem::take(&mut self.model));
                let changed = was != next;
                (self.queued, self.usd, self.model) = next;
                changed
            }
            Body::Wire(Outbound::Jobs { running }) => {
                std::mem::replace(&mut self.jobs, running.len()) != running.len()
            }
            Body::Wire(Outbound::SubagentStarted { .. }) => self.agents.insert(frame.path.clone()),
            Body::Wire(Outbound::SubagentStopped { .. }) => self.agents.remove(&frame.path),
            _ => false,
        }
    }

    /// An event of the conversation's own turn, after which it is `turn`.
    fn event(&mut self, ev: &LoopEvent, turn: &TurnStatus) -> bool {
        let was = self.turn.phase().cloned();
        self.turn.clone_from(turn);
        match ev {
            LoopEvent::Assistant { message } => {
                *self.spent.get_or_insert_with(Usage::default) += &message.usage;
                true
            }
            LoopEvent::TurnEnd { usage, .. } => {
                self.spent = Some(usage.clone());
                true
            }
            _ => {
                // A turn starts: the last one's spend is no longer what
                // the row is about.
                if was.is_none() && self.turn.phase().is_some() {
                    self.spent = None;
                }
                was.as_ref() != self.turn.phase()
            }
        }
    }

    /// A turn runs: the row's clock moves, drawn again every tick.
    pub(crate) fn ticking(&self) -> bool {
        self.turn.phase().is_some()
    }

    /// The row as of `now`, at most `width` columns, with `typed` more lines
    /// waiting that the human typed while a turn ran.
    pub(crate) fn line(&self, now: Instant, typed: usize, width: u16) -> Line<'static> {
        let waiting = self.queued + typed;
        let agents = self.agents.len();
        // (what it says, how much it is needed: the least needed goes first)
        let mut parts: Vec<(String, u8)> = Vec::new();
        if let Some(phase) = self.turn.phase() {
            parts.push((phase_line(phase, now), 5));
        }
        if waiting > 0 {
            parts.push((format!("{waiting} waiting"), 4));
        }
        if self.jobs > 0 {
            parts.push((count(self.jobs, "job"), 3));
        }
        if agents > 0 {
            parts.push((count(agents, "subagent"), 3));
        }
        if let Some(spent) = &self.spent {
            parts.push((cost_line(spent, self.usd), 2));
        }
        if !self.model.is_empty() {
            parts.push((self.model.clone(), 1));
        }
        if self.turn.phase().is_none() {
            parts.push((NEWLINE.to_owned(), 2));
        }
        let wide = |parts: &[(String, u8)]| {
            let text: usize = parts.iter().map(|(p, _)| p.width()).sum();
            text + BETWEEN.width() * parts.len().saturating_sub(1)
        };
        while parts.len() > 1 && wide(&parts) > usize::from(width) {
            let least = (0..parts.len()).min_by_key(|&i| (parts[i].1, usize::MAX - i));
            if let Some(i) = least {
                parts.remove(i);
            }
        }
        let text: Vec<&str> = parts.iter().map(|(p, _)| p.as_str()).collect();
        let dim = Style::default().add_modifier(Modifier::DIM);
        Line::from(Span::styled(text.join(BETWEEN), dim))
    }
}

/// `1 job`, `2 jobs`.
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests;
