//! While the conversation's edits stay in a sandbox, the first row under
//! the composer says so, in the warning's color, at any width the row
//! holds it: the banner that said it has scrolled away, and a test run
//! on the disk tests none of those edits until /apply.

use super::{super::draw::SANDBOX, *};
use crate::{markdown::Style, palette, tui::transcript::ratatui_style};

/// A pane's rows at `~/p/work (main)`, talking to [`MODEL`] at low effort.
fn rows(home: &std::path::Path) -> StatusRow {
    let work = checkout(home, "p/work", "main");
    let mut fed = Fed {
        row: StatusRow::at(Place::of(work, home)),
        ..Fed::default()
    };
    let mut snapshot = status_of(State::Idle, MODEL);
    snapshot.effort = Some("low".into());
    fed.on(&wire_frame(1, Outbound::Status(snapshot)), Instant::now());
    fed.row
}

/// The style the row draws `text` in, if the row shows it.
fn style_of(line: &Line<'_>, text: &str) -> Option<ratatui_core::style::Style> {
    line.spans
        .iter()
        .find(|s| s.content == text)
        .map(|s| s.style)
}

#[test]
fn in_a_sandbox_the_first_row_ends_with_it_in_the_warnings_color() {
    let home = tempfile::tempdir().unwrap();
    let mut row = rows(home.path());
    let real = row.footer(80)[0].clone();
    assert!(!text(&real).contains(SANDBOX), "{}", text(&real));

    assert!(row.set_sandbox(true), "the rows say something else now");
    assert!(!row.set_sandbox(true), "the same again changes nothing");
    let [first, _] = row.footer(80);
    let shown = text(&first);
    assert!(shown.starts_with("~/p/work (main)"), "{shown}");
    assert!(shown.ends_with(SANDBOX), "{shown}");
    assert!(shown.contains(MODEL), "{shown}");
    assert_eq!(shown.width(), 80);
    let warning = Style::fg(palette::current().warning);
    let fg = style_of(&first, SANDBOX).and_then(|s| s.fg);
    assert!(fg.is_some(), "{first:?}");
    assert_eq!(fg, ratatui_style(warning).fg, "{first:?}");
}

/// Narrow, the model goes before the place is cut; then the place is cut
/// at its start, and `sandbox` stays while the row holds it at all.
#[test]
fn a_narrow_row_keeps_the_sandbox_and_drops_the_model_first() {
    let home = tempfile::tempdir().unwrap();
    let mut row = rows(home.path());
    row.set_sandbox(true);
    for width in [10_u16, 16, 24, 40] {
        let [first, _] = row.footer(width);
        let shown = text(&first);
        assert!(shown.width() <= usize::from(width), "{width}: {shown}");
        assert!(shown.ends_with(SANDBOX), "{width}: {shown}");
        assert!(!shown.contains(MODEL), "{width}: {shown}");
    }
    let [first, _] = row.footer(28);
    assert!(text(&first).starts_with("~/p/work (main)"), "{first:?}");
    let [first, _] = row.footer(20);
    assert!(
        text(&first).contains("(main)"),
        "the place's end: {first:?}"
    );
    let [first, _] = row.footer(5);
    assert!(text(&first).width() <= 5, "{first:?}");
}
