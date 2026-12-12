//! The line that ends a turn (PLAN D85): `✻`, how long the turn worked,
//! when it was done and what it spent (its tokens, the part of them spent
//! thinking, what it cost, and the session so far), in the line mode and
//! in the TUI's transcript alike: the TUI's status row says the running
//! turn's, and the next turn takes it over, so the transcript keeps what
//! each turn spent.

use std::{io::Write, time::Duration};

use haest::{Usage, wire::Snapshot};

use super::{Renderer, Tone, blocks::Gap, spinner::clock};

/// A turn that ended: what it spent, and how long it took.
#[derive(Debug, Clone)]
pub(super) struct Ended {
    pub(super) usage: Usage,
    pub(super) duration_ms: u64,
}

/// What the session has spent so far: its USD, and whether some of it is
/// haest's estimate of a call cut before its provider counted it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SessionSpend {
    pub(crate) usd: f64,
    pub(crate) estimated: bool,
}

impl SessionSpend {
    /// The spend `status` says; None when the session keeps no ledger.
    pub(crate) fn of(status: &Snapshot) -> Option<Self> {
        let estimated = status.usd_estimated;
        status.usd.map(|usd| Self { usd, estimated })
    }
}

/// The time of day here (`20:24`), in the system's time zone.
pub(super) fn local_time() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

impl<O: Write, E: Write> Renderer<O, E> {
    /// The turn's end says when it was done as `wall_clock` tells the time
    /// of day ([`local_time`] at a terminal).
    pub(super) fn with_wall_clock(mut self, wall_clock: fn() -> String) -> Self {
        self.wall_clock = wall_clock;
        self
    }

    /// The line that ends `ended`, on stderr, with the session's spend. A
    /// block: set off by a blank row on either side.
    pub(super) fn turn_ended(&mut self, ended: &Ended, session: Option<SessionSpend>) {
        if self.json {
            return;
        }
        let line = turn_end_line(
            ended.duration_ms,
            &(self.wall_clock)(),
            &ended.usage,
            session,
        );
        self.end_line();
        self.open_block();
        self.note(Tone::Dim, &line);
        self.gap = Gap::Block;
    }
}

/// `✻ Worked for 11s · done 20:24 · 11.3k in / 654 out · $0.0009 · session
/// $0.0012`: how long the turn took, when it was done (`done_at`, none when
/// empty), and what it spent ([`cost_line`]).
fn turn_end_line(
    duration_ms: u64,
    done_at: &str,
    usage: &Usage,
    session: Option<SessionSpend>,
) -> String {
    let mut parts = vec![format!("✻ Worked for {}", took(duration_ms))];
    if !done_at.is_empty() {
        parts.push(format!("done {done_at}"));
    }
    parts.push(cost_line(usage, session));
    parts.join(" · ")
}

/// `4.2s` under ten seconds, then as the spinner counts (`11s`, `2m 05s`).
fn took(ms: u64) -> String {
    if ms < 10_000 {
        return format!("{:.1}s", ms as f64 / 1000.0);
    }
    clock(Duration::from_millis(ms))
}

/// `11.3k in / 654 out (320 thinking) · $0.0123 · session $0.0456`: what a
/// turn spent, and the session so far when `session` is given and shows
/// as a figure the turn's does not (on the first turn the two are one). A
/// turn whose usage is partly haest's estimate ([`Usage::estimated`]: a call
/// cut before its provider counted it) shows its tokens and cost as `≈`,
/// and a session whose spend holds one ([`SessionSpend::estimated`]) its
/// figure. The TUI's status row says the running turn's the same way.
pub(crate) fn cost_line(usage: &Usage, session: Option<SessionSpend>) -> String {
    let input = (usage.input)
        .saturating_add(usage.cache_read)
        .saturating_add(usage.cache_write);
    let (i, o) = (tokens(input), tokens(usage.output));
    let mut counts = format!("{}{i} in / {o} out", about(usage.estimated));
    if usage.reasoning > 0 {
        counts.push_str(&format!(" ({} thinking)", tokens(usage.reasoning)));
    }
    let turn = usage.cost_usd.map(|usd| spend(usd, usage.estimated));
    let session = session
        .map(|s| spend(s.usd, s.estimated))
        .filter(|s| turn.as_ref() != Some(s));
    let mut parts = vec![counts];
    parts.extend(turn);
    parts.extend(session.map(|s| format!("session {s}")));
    parts.join(" · ")
}

/// `$0.0123` as haest's text shows a spend, `≈$0.0123` when some of it is
/// haest's estimate of a call cut before its provider counted it: the one
/// place the CLI writes that mark on a spend.
pub(crate) fn spend(usd: f64, estimated: bool) -> String {
    format!("{}${usd:.4}", about(estimated))
}

/// The share of a budget from which its figure shows in the warning's
/// color, and the one from which it shows in the error's: Claude Code's
/// context-bar thresholds (its status line docs, 70% and 90%).
const WARN_AT: f64 = 0.7;
const DANGER_AT: f64 = 0.9;

/// `$2.4345/$20`: the conversation's spend against its USD cap `cap`
/// (above 0), as [`spend`] writes a spend and the ledger a cap, in the
/// tone that says how near the cap it is: dim under 70%, the warning's
/// from 70%, the error's from 90%.
pub(crate) fn budget(spent: SessionSpend, cap: f64) -> (String, Tone) {
    let share = spent.usd / cap;
    let tone = if share >= DANGER_AT {
        Tone::Error
    } else if share >= WARN_AT {
        Tone::Warning
    } else {
        Tone::Dim
    };
    (
        format!("{}/${cap}", spend(spent.usd, spent.estimated)),
        tone,
    )
}

/// `≈` before a figure that holds an estimate.
fn about(estimated: bool) -> &'static str {
    if estimated { "≈" } else { "" }
}

/// A count of tokens as a human reads it: `654`, `11.3k`, `1.2M`.
pub(crate) fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        // Up to where the tenth would round to 1000.0k.
        1000..999_950 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// `12% of 200.0k`: how much of `window` `used` is, a tenth of a percent
/// under 10 (`0.9%`), where a whole one would say nothing. The TUI's row
/// and `haest attach`'s first line say the context so.
pub(crate) fn share(used: u64, window: u64) -> String {
    let pct = used as f64 * 100.0 / window as f64;
    let pct = if pct < 10.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    };
    format!("{pct} of {}", tokens(window))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The counts a line shows, in order, as the numbers they stand for
    /// (`11.3k` is 11300).
    fn counts(line: &str) -> Vec<u64> {
        line.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'k' || c == 'M'))
            .filter_map(|n| {
                let (num, scale) = match n.strip_suffix('k') {
                    Some(n) => (n, 1e3),
                    None => n.strip_suffix('M').map_or((n, 1.0), |n| (n, 1e6)),
                };
                num.parse::<f64>().ok().map(|v| (v * scale).round() as u64)
            })
            .collect()
    }

    /// The reasoning a provider reports is on the cost line; a count of 0
    /// adds nothing to it.
    #[test]
    fn the_cost_line_counts_thinking_only_when_there_was_some() {
        let none = Usage::default().with_input(1000).with_output(567);
        let thought = none.clone().with_reasoning(320);
        assert_eq!(counts(&cost_line(&thought, None)), [1000, 567, 320]);
        assert_eq!(counts(&cost_line(&none, None)), [1000, 567]);
    }

    /// The session's spend `usd`, `estimated` in part or counted by the
    /// providers.
    fn session(usd: f64, estimated: bool) -> Option<SessionSpend> {
        Some(SessionSpend { usd, estimated })
    }

    /// A turn whose usage is partly haest's estimate (a call cut before its
    /// provider counted it) shows its figures as approximate, and a
    /// session's spend that holds one shows its figure so, on that turn's
    /// line and every later one; the same figures counted by the provider
    /// show none.
    #[test]
    fn an_estimated_spend_is_shown_as_approximate() {
        let counted = Usage::default()
            .with_input(233)
            .with_output(80)
            .with_cost_usd(0.0007);
        let estimated = counted.clone().with_estimated(true);
        // (how many figures are marked approximate, the figures)
        let shown = |usage: &Usage, session| {
            let line = cost_line(usage, session);
            (line.matches('≈').count(), counts(&line))
        };
        assert_eq!(shown(&counted, session(0.0012, false)).0, 0);
        let (marked, figures) = shown(&estimated, session(0.0012, true));
        assert_eq!(marked, 3, "the tokens, the turn's cost, the session's");
        assert_eq!(figures, shown(&counted, session(0.0012, false)).1);
        let later = shown(&counted, session(0.0019, true));
        assert_eq!(later.0, 1, "a later counted turn: the session's");
    }

    /// Counts summed up to their cap (`u64::MAX`, a provider's word) are
    /// shown, never an overflow.
    #[test]
    fn counts_at_their_cap_do_not_overflow() {
        let full = Usage::default()
            .with_input(u64::MAX)
            .with_cache_read(1)
            .with_cache_write(1);
        assert!(!cost_line(&full, None).is_empty());
    }

    /// The session's spend is shown once it says something the turn's does
    /// not: on the first turn the two are one figure, shown once; a session
    /// whose spend shows as the turn's (it differs past the shown digits)
    /// is that figure too. A turn with no cost shows the session's.
    #[test]
    fn the_sessions_spend_shows_once_it_differs_from_the_turns() {
        let dollars = |line: &str| line.matches('$').count();
        let counted = |usd| session(usd, false);
        let unpriced = Usage::default().with_input(1000).with_output(50);
        let turn = unpriced.clone().with_cost_usd(0.0009);
        assert_eq!(dollars(&cost_line(&turn, counted(0.0009))), 1);
        assert_eq!(dollars(&cost_line(&turn, counted(0.000_900_000_1))), 1);
        assert_eq!(dollars(&cost_line(&turn, counted(0.0018))), 2);
        assert_eq!(dollars(&cost_line(&turn, None)), 1);
        assert_eq!(dollars(&cost_line(&unpriced, counted(0.0009))), 1);
    }

    /// A spend against its budget is dim until 70% of it, in the
    /// warning's tone from there and the error's from 90%, spent past it
    /// too; an estimated spend is marked as any spend is.
    #[test]
    fn a_budget_is_dim_then_a_warning_then_an_error_as_it_nears_the_cap() {
        let tone = |usd| budget(session(usd, false).unwrap(), 20.0).1;
        let (dim, warn, error) = (Tone::Dim, Tone::Warning, Tone::Error);
        let tones = [0.0, 13.9, 14.0, 17.9, 18.0, 25.0].map(tone);
        assert_eq!(tones, [dim, dim, warn, warn, error, error]);
        let (text, _) = budget(session(2.4345, true).unwrap(), 20.0);
        assert_eq!(text.matches('≈').count(), 1, "{text}");
        assert_eq!(counts(&text), counts("$2.4345/$20"), "{text}");
    }

    /// The turn's end says how long it worked, when it was done (where a
    /// time is known) and what it spent.
    #[test]
    fn the_turn_end_says_how_long_when_and_what_it_spent() {
        let usage = Usage::default()
            .with_input(11_325)
            .with_output(654)
            .with_cost_usd(0.0009);
        let line = turn_end_line(11_400, "20:24", &usage, session(0.0012, false));
        assert!(line.contains("11s") && line.contains("20:24"), "{line}");
        let spent = counts(&line);
        assert!(spent.contains(&11_300) && spent.contains(&654), "{line}");
        assert!(line.contains("$0.0012"), "{line}");
        let bare = turn_end_line(4_200, "", &usage, None);
        assert!(bare.contains("4.2s") && !bare.contains("done"), "{bare}");
    }
}
