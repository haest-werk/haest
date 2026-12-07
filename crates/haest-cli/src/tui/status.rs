//! The rows around the composer. Above it, the activity row: what the
//! running turn does and for how long (the spinner's phases), the inputs
//! that wait, the jobs and subagents that run; blank when none does. Under
//! it, as pi has them, two rows: where haest works and on which branch,
//! with the model and its effort at the right, and `sandbox` after them
//! while the edits stay in one; what the turn has spent (the cost line) and
//! how full the context is, with the key for a new line at the right
//! between turns. They follow the stream's frames; what does not fit a row
//! is left out, the least needed first.

mod fit;

use std::{collections::HashSet, time::Instant};

use haest::{
    LoopEvent, Usage,
    session::{Body, Frame},
    wire::{Outbound, Path},
};
use ratatui_core::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use self::fit::{beside, cut_end, cut_start, dim, keeping, sides};
use super::transcript::ratatui_style;
use crate::{
    place::Place,
    render::{
        SessionSpend, Tone, TurnStatus, cost_line, count, effort, inert, phase_line, share,
        stop_key,
    },
};

/// Between two parts of a row.
const BETWEEN: &str = " · ";

/// Between turns: the key for a new line in the composer that every
/// terminal sends, tmux with no extended keys too, where Shift+Enter is
/// Enter (Alt+Enter works too; Shift+Enter where the terminal tells it
/// apart).
const NEWLINE: &str = "Ctrl+J new line";

/// What the rows say while the edits stay in a sandbox: until /apply they
/// are not on the disk, so a test run there tests none of them.
const SANDBOX: &str = "sandbox";

#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts the rows show: an estimate, a sandbox, a stop asked, whose /compact"
)]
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
    /// The conversation's edits stay in a sandbox until /apply.
    sandbox: bool,
    /// The running turn was asked to stop: a second Ctrl+C quits.
    stopping: bool,
    /// The human's /compact is another terminal's to stop (`haest attach`
    /// to a session a terminal hosts): Ctrl+C here does nothing to it, so
    /// the row shows no key for it.
    compaction_elsewhere: bool,
}

impl StatusRow {
    /// The rows of a pane at `place`.
    pub(crate) fn at(place: Place) -> Self {
        Self {
            place: Some(place),
            ..Self::default()
        }
    }

    /// The conversation's edits stay in a sandbox (`on`), or go to the
    /// disk: true when the rows say something else now.
    pub(crate) fn set_sandbox(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.sandbox, on) != on
    }

    /// The running turn was asked to stop (`asked`), or a new one started:
    /// true when the rows say something else now.
    pub(crate) fn set_stopping(&mut self, asked: bool) -> bool {
        std::mem::replace(&mut self.stopping, asked) != asked
    }

    /// The human's /compact is another terminal's to stop: the row shows
    /// it with no stop key.
    #[cfg(any(feature = "daemon", test))]
    pub(crate) fn compaction_elsewhere(&mut self) {
        self.compaction_elsewhere = true;
    }

    /// `frame` came, and the renderer, having seen it, says what runs is
    /// `turn` (a turn, or the human's /compact): true when the rows say
    /// something else now.
    pub(crate) fn on(&mut self, frame: &Frame, turn: &TurnStatus) -> bool {
        let main = frame.path.is_main();
        // What runs moves only on the conversation's own frames
        // (`TurnStatus::on_frame`).
        let (starts, moved) = if main {
            let was = self.turn.phase().cloned();
            self.turn.clone_from(turn);
            let now = self.turn.phase();
            (was.is_none() && now.is_some(), was.as_ref() != now)
        } else {
            (false, false)
        };
        let changed = match &frame.body {
            Body::Loop(ev) if main => self.event(ev, starts),
            Body::Wire(Outbound::Status(s)) if main => {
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
            Body::Wire(Outbound::SubagentStarted(_)) => self.agents.insert(frame.path.clone()),
            Body::Wire(Outbound::SubagentStopped { .. }) => self.agents.remove(&frame.path),
            _ => false,
        };
        changed || moved
    }

    /// An event of the conversation's own turn; `starts`, a turn started
    /// with it: true when the rows say something else now, beyond what
    /// runs.
    fn event(&mut self, ev: &LoopEvent, starts: bool) -> bool {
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
                if starts {
                    self.spent = None;
                    self.before = self.usd;
                    self.priced_estimate = false;
                }
                false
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

    /// A turn or the human's /compact runs: the row's clock moves, drawn
    /// again every tick.
    pub(crate) fn ticking(&self) -> bool {
        self.turn.phase().is_some()
    }

    /// The activity row as of `now`, at most `width` columns, with `typed`
    /// more lines waiting that the human typed while a turn ran: empty
    /// while nothing runs or waits. While a turn or the human's /compact
    /// runs it ends with the key that stops it, or once a stop was asked,
    /// the key that quits ([`stop_key`]): the first part to go on a narrow
    /// row. A /compact another terminal stops has no key here.
    pub(crate) fn activity(&self, now: Instant, typed: usize, width: u16) -> Line<'static> {
        let waiting = self.queued + typed;
        let agents = self.agents.len();
        // (what it says, how much it is needed: the least needed goes first)
        let mut parts: Vec<(String, u8)> = Vec::new();
        let phase = self.turn.phase();
        if let Some(phase) = phase {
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
        if phase.is_some_and(|p| !(self.compaction_elsewhere && p.compacting())) {
            parts.push((stop_key(self.stopping).to_owned(), 1));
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

    /// The two rows under the composer, `width` columns each: where, with
    /// which model, and whether in a sandbox; what the turn spent and the
    /// context's use, and between turns the key for a new line.
    pub(crate) fn footer(&self, width: u16) -> [Line<'static>; 2] {
        let width = usize::from(width);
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
            self.place_row(width),
            sides(&spent.join(BETWEEN), key, width, cut_end),
        ]
    }

    /// The first row under the composer, `width` wide: the place at the
    /// left; the model and its effort (`low effort`, as the banner says it)
    /// at the right, then `sandbox` in the warning's color while the edits
    /// stay in one. Narrow, the model goes first; `sandbox` stays, the place
    /// cut at its start to leave it room.
    fn place_row(&self, width: usize) -> Line<'static> {
        let place = self.place.as_ref().map(Place::line).unwrap_or_default();
        let mut model = match &self.effort {
            Some(word) if !self.model.is_empty() => {
                format!("{}{BETWEEN}{}", self.model, effort(word))
            }
            _ => self.model.clone(),
        };
        if !self.sandbox {
            return sides(&place, &model, width, cut_start);
        }
        let marker = Span::styled(SANDBOX, ratatui_style(Tone::Warning.style()));
        if !model.is_empty() {
            model.push_str(BETWEEN);
        }
        let right = [Span::styled(model, dim()), marker.clone()];
        beside(&place, &right, width).unwrap_or_else(|| keeping(&place, marker, width))
    }
}

#[cfg(test)]
mod tests;
