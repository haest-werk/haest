//! The conversation's spend against its USD cap on the second row under
//! the composer (T147): `$2.4345/$20` at the right, dim under 70% of the
//! cap, in the warning's color from 70% and the error's from 90%, kept
//! while the row holds it at all; with no cap, the row is as it was.

use super::*;
use crate::{markdown::Style, palette, tui::transcript::ratatui_style};

/// A conversation that has spent `usd` of a `cap` (None: no cap), with one
/// turn's spend on the row, between turns.
fn rows(usd: f64, cap: Option<f64>) -> StatusRow {
    let now = Instant::now();
    let mut fed = Fed::default();
    let mut snapshot = status_of(State::Idle, MODEL);
    snapshot.usd = Some(usd);
    snapshot.max_usd = cap;
    snapshot.context = Some(24_000);
    snapshot.window = Some(200_000);
    fed.on(&wire_frame(1, Outbound::Status(snapshot)), now);
    let usage = Usage::default()
        .with_input(11_300)
        .with_output(654)
        .with_cost_usd(0.0009);
    let end = LoopEvent::turn_end(haest::TurnOutcome::new(StopReason::EndTurn), usage, 1);
    fed.on(&loop_frame(2, end), now);
    fed.row
}

/// The span of `line` that shows the budget, if it shows.
fn budget_span<'a>(line: &'a Line<'_>) -> Option<&'a ratatui_core::text::Span<'a>> {
    line.spans.iter().find(|s| s.content.contains("/$"))
}

#[test]
fn the_spend_shows_against_its_cap_at_the_right_before_the_key() {
    let [_, spent] = rows(2.4345, Some(20.0)).footer(100);
    let shown = text(&spent);
    assert_eq!(shown.width(), 100);
    assert!(shown.starts_with("11.3k in / 654 out"), "{shown}");
    assert!(shown.contains("12% of 200.0k"), "{shown}");
    assert!(shown.ends_with("$2.4345/$20 · Ctrl+J new line"), "{shown}");
    // The turn's spend, then the conversation's against its cap; the cost
    // line says no `session` figure of its own.
    assert_eq!(dollars(&shown), ["$0.0009", "$2.4345/$20"], "{shown}");
}

/// Dim (the row's own style) under 70% of the cap, the warning's color
/// from 70% and the error's from 90%.
#[test]
fn the_budget_turns_the_warnings_then_the_errors_color_near_the_cap() {
    let fg = |usd| {
        let [_, spent] = rows(usd, Some(20.0)).footer(100);
        let span = budget_span(&spent).cloned().expect("the budget shows");
        (span.style.fg, span.style)
    };
    let (under, style) = fg(2.4345);
    assert_eq!(under, None);
    assert_eq!(style, super::super::fit::dim());
    let warning = ratatui_style(Style::fg(palette::current().warning)).fg;
    let error = ratatui_style(Style::fg(palette::current().error)).fg;
    assert!(warning.is_some() && error.is_some() && warning != error);
    assert_eq!(fg(14.0).0, warning, "at 70%");
    assert_eq!(fg(17.5).0, warning, "at 87.5%");
    assert_eq!(fg(18.0).0, error, "at 90%");
    assert_eq!(fg(19.9).0, error, "at 99.5%");
}

/// Narrow, the key goes first, then the spent side is cut at its end; the
/// budget stays while the row holds it, and the row never overflows.
#[test]
fn a_narrow_row_keeps_the_budget_and_drops_the_key_first() {
    let row = rows(18.5, Some(20.0));
    for width in [16_u16, 24, 40, 60] {
        let [_, spent] = row.footer(width);
        let shown = text(&spent);
        assert!(shown.width() <= usize::from(width), "{width}: {shown}");
        assert!(shown.ends_with("$18.5000/$20"), "{width}: {shown}");
        assert!(!shown.contains("Ctrl+J"), "{width}: {shown}");
    }
    let [_, wide] = row.footer(120);
    assert!(text(&wide).ends_with("Ctrl+J new line"), "{}", text(&wide));
    let [_, tiny] = row.footer(5);
    assert!(text(&tiny).width() <= 5, "{tiny:?}");
}

/// With no cap (none set, or 0) the row is as before: the conversation's
/// spend on the cost line as `session`, no budget.
#[test]
fn with_no_cap_the_row_shows_no_budget() {
    let [_, spent] = rows(2.4345, None).footer(100);
    let shown = text(&spent);
    assert!(!shown.contains("/$"), "{shown}");
    assert!(shown.contains("session $2.4345"), "{shown}");
}

/// A status from a peer that says a cap of 0, a negative one or one that
/// is no number says no cap: the row shows no budget (no `$x/$0`, red
/// from a division by 0).
#[test]
fn a_cap_that_is_no_positive_amount_shows_no_budget() {
    for cap in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        let [_, spent] = rows(2.4345, Some(cap)).footer(100);
        let shown = text(&spent);
        assert!(!shown.contains("/$"), "{cap}: {shown}");
        assert!(shown.contains("session $2.4345"), "{cap}: {shown}");
    }
}

/// A new cap (`/budget`) changes the rows as its status comes; the same
/// cap again changes nothing.
#[test]
fn a_new_cap_redraws_the_row() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let capped = |seq, cap| {
        let mut s = status_of(State::Idle, MODEL);
        s.usd = Some(1.0);
        s.max_usd = cap;
        wire_frame(seq, Outbound::Status(s))
    };
    fed.on(&capped(1, Some(20.0)), now);
    assert!(fed.on(&capped(2, Some(40.0)), now));
    assert!(!fed.on(&capped(3, Some(40.0)), now));
    assert!(text(&fed.row.footer(80)[1]).contains("$1.0000/$40"));
    assert!(fed.on(&capped(4, None), now));
    assert!(!text(&fed.row.footer(80)[1]).contains("/$"));
}
