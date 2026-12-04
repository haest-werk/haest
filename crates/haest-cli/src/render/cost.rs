//! The cost line after a turn: its tokens, the part of them spent thinking,
//! and what it cost.

use std::io::Write;

use haest::Usage;

use super::{Renderer, Tone};

impl<O: Write, E: Write> Renderer<O, E> {
    /// The cost line after a turn, on stderr ([`cost_line`]). The TUI's
    /// status row says it instead.
    pub(crate) fn usage(&mut self, usage: &Usage, total_usd: Option<f64>) {
        if self.json || self.pane.is_some() {
            return;
        }
        self.note(Tone::Dim, &cost_line(usage, total_usd));
    }
}

/// `1234 in / 567 out tokens (320 thinking), $0.0123 (session $0.0456)`:
/// what a turn spent, and the session so far when `total_usd` is given.
/// The TUI's status row says the running turn's the same way.
pub(crate) fn cost_line(usage: &Usage, total_usd: Option<f64>) -> String {
    let input = (usage.input)
        .saturating_add(usage.cache_read)
        .saturating_add(usage.cache_write);
    let mut line = format!("{input} in / {} out tokens", usage.output);
    if usage.reasoning > 0 {
        line.push_str(&format!(" ({} thinking)", usage.reasoning));
    }
    if let Some(c) = usage.cost_usd {
        line.push_str(&format!(", ${c:.4}"));
    }
    if let Some(t) = total_usd {
        line.push_str(&format!(" (session ${t:.4})"));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost_line(usage: &Usage) -> String {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        Renderer::new(&mut out, &mut err, false, false).usage(usage, None);
        assert!(out.is_empty(), "the cost line is not the answer");
        String::from_utf8(err).unwrap()
    }

    /// The counts a line shows, in order.
    fn counts(line: &str) -> Vec<u64> {
        line.split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect()
    }

    /// The reasoning a provider reports is on the cost line; a count of 0
    /// adds nothing to it.
    #[test]
    fn the_cost_line_counts_thinking_only_when_there_was_some() {
        let thought = Usage {
            input: 1000,
            output: 567,
            reasoning: 320,
            ..Usage::default()
        };
        let none = Usage {
            reasoning: 0,
            ..thought.clone()
        };
        assert_eq!(counts(&cost_line(&thought)), [1000, 567, 320]);
        assert_eq!(counts(&cost_line(&none)), [1000, 567]);
    }

    /// Counts summed up to their cap (`u64::MAX`, a provider's word) are
    /// shown, never an overflow.
    #[test]
    fn counts_at_their_cap_do_not_overflow() {
        let full = Usage {
            input: u64::MAX,
            cache_read: 1,
            cache_write: 1,
            ..Usage::default()
        };
        assert!(cost_line(&full).contains(&u64::MAX.to_string()));
    }
}
