//! The rows around the composer. Above it, the activity row: what the
//! running turn does and for how long (the spinner's phases), the inputs
//! that wait, the jobs and subagents that run; blank when none does. Under
//! it, as pi has them, two rows: where haest works and on which branch,
//! with the model and its effort at the right; what the turn has spent
//! (the cost line) and how full the context is, with the key for a new
//! line at the right between turns. They follow the stream's frames; what
//! does not fit a row is left out, the least needed first.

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
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    place::Place,
    render::{SessionSpend, TurnStatus, cost_line, inert, phase_line, tokens},
};

/// Between two parts of a row.
const BETWEEN: &str = " · ";

/// Between turns: the key for a new line in the composer that every
/// terminal sends, tmux with no extended keys too, where Shift+Enter is
/// Enter (Alt+Enter works too; Shift+Enter where the terminal tells it
/// apart).
const NEWLINE: &str = "Ctrl+J new line";

/// The fewest columns between a row's left side and its right.
const APART: usize = 2;

#[derive(Debug, Clone, Default)]
pub(crate) struct StatusRow {
    /// The renderer's own view of the running turn (the spinner's), as of
    /// the last frame: the row keeps none of its own.
    turn: TurnStatus,
    /// Where haest works; None where the pane was not told.
    place: Option<Place>,
    model: String,
    /// The model's reasoning effort, as the last status said.
    effort: Option<String>,
    /// What the last model call put in the context, and the window it is
    /// measured against, as the last status said.
    context: Option<(u64, u64)>,
    /// The running turn's spend so far (its model calls), or once it ended,
    /// the whole turn's; None before a turn's first model call ends.
    spent: Option<Usage>,
    /// The conversation's spend, as the last status said.
    usd: Option<SessionSpend>,
    /// The conversation's spend when the running turn started: a status
    /// says it only now and then, the turn's own spend comes with each of
    /// its model calls.
    before: Option<SessionSpend>,
    /// A priced call of the running turn is haest's estimate: it is in the
    /// conversation's USD, which the ledger marks for it. An unpriced one
    /// adds nothing to that USD, and marks nothing.
    priced_estimate: bool,
    /// Inputs that wait for a turn, as the last status said.
    queued: usize,
    jobs: usize,
    /// The subagents running, by their path in the stream.
    agents: HashSet<Path>,
}

impl StatusRow {
    /// The rows of a pane at `place`.
    pub(crate) fn at(place: Place) -> Self {
        Self {
            place: Some(place),
            ..Self::default()
        }
    }

    /// `frame` came, and the renderer, having seen it, says the turn is
    /// `turn`: true when the rows say something else now.
    pub(crate) fn on(&mut self, frame: &Frame, turn: &TurnStatus) -> bool {
        match &frame.body {
            Body::Loop(ev) if frame.path.is_main() => self.event(ev, turn),
            Body::Wire(Outbound::Status(s)) if frame.path.is_main() => {
                let model = inert(&s.model_spec).into_owned();
                let effort = s.effort.as_deref().map(|e| inert(e).into_owned());
                let context = s.context.zip(s.window).filter(|(_, w)| *w > 0);
                let next = (s.queued, SessionSpend::of(s), model, effort, context);
                let was = (
                    self.queued,
                    self.usd,
                    std::mem::take(&mut self.model),
                    self.effort.take(),
                    self.context,
                );
                let changed = was != next;
                (self.queued, self.usd, self.model, self.effort, self.context) = next;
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
                let u = &message.usage;
                *self.spent.get_or_insert_with(Usage::default) += u;
                self.priced_estimate |= u.estimated && u.cost_usd.is_some();
                true
            }
            LoopEvent::TurnEnd { usage, .. } => {
                self.spent = Some(usage.clone());
                // Until the status after the turn says it.
                self.usd = self.session().or(self.usd);
                // The turn may have switched the branch.
                if let Some(place) = &mut self.place {
                    place.look_again();
                }
                true
            }
            _ => {
                // A turn starts: the last one's spend is no longer what
                // the row is about.
                if was.is_none() && self.turn.phase().is_some() {
                    self.spent = None;
                    self.before = self.usd;
                    self.priced_estimate = false;
                }
                was.as_ref() != self.turn.phase()
            }
        }
    }

    /// The conversation's spend with the running turn's so far in it,
    /// marked as the ledger marks it: once a priced call is an estimate,
    /// before the turn, in it, or as a status in it says (a subagent's).
    fn session(&self) -> Option<SessionSpend> {
        let turn = self.spent.as_ref().and_then(|u| u.cost_usd);
        let said = self.usd.is_some_and(|s| s.estimated);
        self.before.map(|before| SessionSpend {
            usd: before.usd + turn.unwrap_or(0.0),
            estimated: before.estimated || said || self.priced_estimate,
        })
    }

    /// A turn runs: the row's clock moves, drawn again every tick.
    pub(crate) fn ticking(&self) -> bool {
        self.turn.phase().is_some()
    }

    /// The activity row as of `now`, at most `width` columns, with `typed`
    /// more lines waiting that the human typed while a turn ran: empty
    /// while nothing runs or waits.
    pub(crate) fn activity(&self, now: Instant, typed: usize, width: u16) -> Line<'static> {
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
        let text = cut_end(&text.join(BETWEEN), usize::from(width));
        Line::from(Span::styled(text, dim()))
    }

    /// The two rows under the composer, `width` columns each: where and
    /// with which model; what the turn spent and the context's use, and
    /// between turns the key for a new line.
    pub(crate) fn footer(&self, width: u16) -> [Line<'static>; 2] {
        let width = usize::from(width);
        let place = self.place.as_ref().map(Place::line).unwrap_or_default();
        let model = match &self.effort {
            Some(effort) if !self.model.is_empty() => format!("{}{BETWEEN}{effort}", self.model),
            _ => self.model.clone(),
        };
        let mut spent: Vec<String> = Vec::new();
        if let Some(usage) = &self.spent {
            let usd = if self.turn.phase().is_some() {
                self.session()
            } else {
                self.usd
            };
            spent.push(cost_line(usage, usd));
        }
        if let Some((used, window)) = self.context {
            spent.push(format!("context {}", share(used, window)));
        }
        let key = if self.turn.phase().is_none() {
            NEWLINE
        } else {
            ""
        };
        [
            sides(&place, &model, width, cut_start),
            sides(&spent.join(BETWEEN), key, width, cut_end),
        ]
    }
}

/// `left` at a row's start and `right` at its end, `width` wide; with no
/// room for both, `left` alone, cut by `cut` where it is too long.
fn sides(left: &str, right: &str, width: usize, cut: fn(&str, usize) -> String) -> Line<'static> {
    let room = width.saturating_sub(left.width() + APART);
    let text = if right.is_empty() || right.width() > room {
        cut(left, width)
    } else {
        let gap = width - left.width() - right.width();
        format!("{left}{:gap$}{right}", "")
    };
    Line::from(Span::styled(text, dim()))
}

/// `text` in `width` columns: its start, then `…`.
fn cut_end(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        kept.push(c);
        used += w;
    }
    kept + "…"
}

/// `text` in `width` columns: `…`, then its end (a path's last directory
/// and its branch say most).
fn cut_start(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        kept.push(c);
        used += w;
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

/// The rows' style: they are about the work, never the work itself.
fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// `12% of 200.0k`: how much of `window` `used` is, a tenth of a percent
/// under 10 (`0.9%`), where a whole one would say nothing.
fn share(used: u64, window: u64) -> String {
    let pct = used as f64 * 100.0 / window as f64;
    let pct = if pct < 10.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    };
    format!("{pct} of {}", tokens(window))
}

/// `1 job`, `2 jobs`.
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests;
