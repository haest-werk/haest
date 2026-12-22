//! The rows drawn from what a [`StatusRow`] knows: the activity row above
//! the composer, and the two under it, each fitted to its width
//! ([`fit`](super::fit)).

use std::time::Instant;

use ratatui_core::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::{
    StatusRow,
    fit::{beside, cut_end, cut_start, dim, keeping, sides},
};
use crate::{
    place::Place,
    render::{Tone, budget, cost_line, counted, effort, phase_line, share, stop_key},
    tui::transcript::ratatui_style,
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
pub(super) const SANDBOX: &str = "sandbox";

impl StatusRow {
    /// The activity row as of `now`, at most `width` columns: empty while
    /// nothing runs. What waits has its own rows ([`Self::queued`]). While
    /// a turn runs it ends with the key that stops it, or once a stop was
    /// asked, the key that quits ([`stop_key`]): the first part to go on a
    /// narrow row. The human's /compact has no key: attached, Ctrl+C stops
    /// a turn alone (PLAN G17), and the row is one for the TUI in one
    /// process and attached.
    pub(crate) fn activity(&self, now: Instant, width: u16) -> Line<'static> {
        let agents = self.agents.len();
        // (what it says, how much it is needed: the least needed goes first)
        let mut parts: Vec<(String, u8)> = Vec::new();
        let phase = self.turn.phase();
        if let Some(phase) = phase {
            parts.push((phase_line(phase, now), 5));
        }
        if self.jobs > 0 {
            parts.push((counted(self.jobs, "job"), 3));
        }
        if self.automations > 0 {
            parts.push((counted(self.automations, "automation"), 2));
        }
        if agents > 0 {
            parts.push((counted(agents, "subagent"), 3));
        }
        if phase.is_some_and(|p| !p.compacting()) {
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

    /// The rows of the inputs that wait for a turn, `width` columns each:
    /// those the conversation queued first (they run first), then `typed`,
    /// the lines the human typed here that were not sent at once.
    pub(crate) fn queued<'a>(
        &'a self,
        typed: impl Iterator<Item = &'a str>,
        width: u16,
    ) -> Vec<Line<'static>> {
        let unseen = self.queued.saturating_sub(self.waiting.len());
        super::queued::rows(
            self.waiting.iter().map(String::as_str),
            unseen,
            typed,
            width,
        )
    }

    /// The two rows under the composer, `width` columns each: where, with
    /// which model, and whether in a sandbox; what the turn spent and the
    /// context's use, the conversation's spend against its budget, and
    /// between turns the key for a new line.
    pub(crate) fn footer(&self, width: u16) -> [Line<'static>; 2] {
        let width = usize::from(width);
        let usd = if self.turn.phase().is_some() {
            self.session()
        } else {
            self.usd
        };
        // With a cap, the conversation's spend shows against it, and the
        // cost line leaves it to that.
        let budget = self.max_usd.zip(usd).map(|(cap, spent)| budget(spent, cap));
        let mut spent: Vec<String> = Vec::new();
        if let Some(usage) = &self.spent {
            spent.push(cost_line(usage, usd.filter(|_| budget.is_none())));
        }
        if let Some((used, window)) = self.context {
            spent.push(format!("context {}", share(used, window)));
        }
        let key = if self.turn.phase().is_none() {
            NEWLINE
        } else {
            ""
        };
        let spent = spent.join(BETWEEN);
        let row = match budget {
            Some(budget) => spend_row(&spent, budget, key, width),
            None => sides(&spent, key, width, cut_end),
        };
        [self.place_row(width), row]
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
        beside(&place, &right, width).unwrap_or_else(|| keeping(&place, marker, width, cut_start))
    }
}

/// The second row under the composer with a budget: what was spent at the
/// left; the budget (`$2.4345/$20` in its tone, [`budget`]) at the right,
/// then `key`. Narrow, the key goes first, then the left side is cut at its
/// end; the budget stays while the row holds it at all.
fn spend_row(spent: &str, (text, tone): (String, Tone), key: &str, width: usize) -> Line<'static> {
    let budget = Span::styled(text, ratatui_style(tone.style()));
    let with_key = [
        budget.clone(),
        Span::styled(format!("{BETWEEN}{key}"), dim()),
    ];
    let both = if key.is_empty() {
        None
    } else {
        beside(spent, &with_key, width)
    };
    both.or_else(|| beside(spent, std::slice::from_ref(&budget), width))
        .unwrap_or_else(|| keeping(spent, budget, width, cut_end))
}
