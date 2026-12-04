//! Tool blocks in the TUI's transcript, and Ctrl+O.

use std::time::Instant;

use crossterm::event::{KeyCode, KeyModifiers};

use super::{app, key, transcript};
use crate::{
    markdown::{Line, Span},
    render::Block,
    tui::handle::Handoff,
};

fn rows(texts: &[&str]) -> Vec<Line> {
    texts
        .iter()
        .map(|t| Line::from(vec![Span::plain(*t)]))
        .collect()
}

fn block(shown: &[&str], whole: Option<&[&str]>) -> Handoff {
    Handoff::Block(Block {
        rows: rows(shown),
        whole: whole.map(rows),
    })
}

fn ctrl_o(app: &mut super::App<ratatui_core::backend::TestBackend>) {
    key(app, KeyCode::Char('o'), KeyModifiers::CONTROL);
}

/// A block's rows go into the transcript. Ctrl+O puts in the whole of the
/// last one that was cut, even after one that showed whole; before any
/// was cut it says so.
#[test]
fn ctrl_o_shows_the_last_cut_output_whole() {
    let mut app = app(40, 12);
    ctrl_o(&mut app);
    let said = transcript(&app);
    assert!(said.iter().any(|r| !r.trim().is_empty()), "{said:?}");

    let whole: &[&str] = &["one", "two", "three"];
    app.receive(block(&["one", "more"], Some(whole))).unwrap();
    app.receive(block(&["short"], None)).unwrap();
    app.draw(Instant::now()).unwrap();
    let shown = transcript(&app);
    assert!(shown.iter().any(|r| r == "short"), "{shown:?}");
    assert!(!shown.iter().any(|r| r == "three"), "cut: {shown:?}");

    ctrl_o(&mut app);
    let after = transcript(&app);
    let short = after.iter().position(|r| r == "short").unwrap();
    assert!(after[short..].iter().any(|r| r == "three"), "{after:?}");
}

/// The pane that comes up mid-turn is handed the last cut output, rows
/// already shown: it shows nothing new, and Ctrl+O shows it whole.
#[test]
fn a_cut_handed_over_shows_nothing_until_ctrl_o() {
    let mut app = app(40, 12);
    let before = transcript(&app);
    app.receive(block(&[], Some(&["one", "two"]))).unwrap();
    app.draw(Instant::now()).unwrap();
    assert_eq!(transcript(&app), before);
    ctrl_o(&mut app);
    assert!(transcript(&app).iter().any(|r| r == "two"));
}
