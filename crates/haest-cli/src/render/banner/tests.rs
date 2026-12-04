//! The banner: its rows of text, and the two columns it lays them out in
//! beside the mascot at any width.

use super::*;
use crate::render::screen::Tty;

const ALL: [Mascot; 3] = [Mascot::Horse, Mascot::Knight, Mascot::Trojan];

/// A path longer than a row of 100 columns.
const LONG_CWD: &str = "~/projects/haest/.claude/worktrees/g6-mascot/crates/haest-cli/src/render/banner/mascot (wt/g6-mascot)";

fn welcome() -> Welcome {
    Welcome {
        model: "anthropic:claude-haiku-5-5".into(),
        effort: Some("low".into()),
        workspace: "real".into(),
        restored: 0,
        mascot: Mascot::Knight,
    }
}

/// Name and version, then the model with its effort and the workspace,
/// then where, then the hint: short rows, no session id.
#[test]
fn the_banner_is_short_rows_of_what_the_conversation_is() {
    let rows: Vec<String> = text_rows(&welcome(), Some("~/p/work (main)".into()))
        .iter()
        .map(Line::text)
        .collect();
    let version = format!("haest {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        rows,
        [
            version.as_str(),
            "anthropic:claude-haiku-5-5 · low · real workspace",
            "~/p/work (main)",
            HINT,
        ]
    );
    let resumed = Welcome {
        effort: None,
        restored: 12,
        ..welcome()
    };
    let rows = text_rows(&resumed, None);
    assert_eq!(
        rows[1].text(),
        "anthropic:claude-haiku-5-5 · real workspace · 12 messages restored"
    );
    assert_eq!(rows.len(), 3);
}

/// The banner's rows at `columns` beside `mascot`, as the screen shows
/// them; and the column its text starts at.
fn laid_out(mascot: Mascot, columns: usize) -> (Vec<Vec<char>>, usize) {
    let palette = crate::palette::dark();
    let art = mascot.rows(Some(&palette));
    let text = text_rows(&welcome(), Some(LONG_CWD.into()));
    let width = columns - 1;
    let rows = beside(Some((&art, mascot.width())), &text, width);
    for row in &rows {
        assert!(
            row.width() <= width,
            "{mascot:?} at {columns}: {:?}",
            row.text()
        );
    }
    let shown = width >= mascot.width() + GAP + TEXT_MIN;
    let column = if shown { mascot.width() + GAP } else { 0 };
    (
        rows.iter().map(|r| r.text().chars().collect()).collect(),
        column,
    )
}

/// At 100, 60, 40 and 30 columns with a long cwd, every row of text
/// starts at one column, a folded row's later rows too, and no row goes
/// past the width. The mascot is drawn left of that column, with the gap
/// between, only while the text has 24 columns beside it; else the text
/// starts at the left edge.
#[test]
fn every_row_of_text_starts_at_one_column_at_any_width() {
    let art = |c: char| "▀▄█".contains(c);
    for mascot in ALL {
        for columns in [100, 60, 40, 30] {
            let (rows, column) = laid_out(mascot, columns);
            let at = format!("{mascot:?} at {columns}");
            let room = (columns >= 60) || (columns, mascot) == (40, Mascot::Knight);
            assert_eq!(column > 0, room, "{at}");
            let mut text_rows = 0;
            for row in &rows {
                let (left, rest) = row.split_at(column.min(row.len()));
                let (mascot_column, gap) = left.split_at(left.len().saturating_sub(GAP));
                assert!(
                    mascot_column.iter().all(|&c| c == ' ' || art(c)),
                    "{at}: {row:?}"
                );
                assert!(!rest.iter().any(|&c| art(c)), "{at}: {row:?}");
                if !rest.is_empty() {
                    assert!(gap.iter().all(|&c| c == ' '), "{at}: {row:?}");
                    assert_ne!(rest[0], ' ', "{at}: {row:?}");
                    text_rows += 1;
                }
            }
            assert!(text_rows > 4, "{at}: the long cwd is folded");
        }
    }
}

/// The text a narrow banner folds is all there, in order: none of it cut.
#[test]
fn a_folded_banner_loses_no_text() {
    let squeeze = |s: &str| s.replace([' ', '·'], "");
    let text = text_rows(&welcome(), Some(LONG_CWD.into()));
    let whole: String = text.iter().map(|row| squeeze(&row.text())).collect();
    for mascot in ALL {
        for columns in [100, 60, 40, 30] {
            let (rows, column) = laid_out(mascot, columns);
            let shown: String = rows
                .iter()
                .map(|row| squeeze(&row.iter().skip(column).collect::<String>()))
                .collect();
            assert_eq!(shown, whole, "{mascot:?} at {columns}");
        }
    }
}

/// A mascot taller than the text has the text centered beside it; text
/// taller than the mascot goes on below it, the mascot's column blank.
#[test]
fn the_text_is_centered_beside_a_taller_mascot_and_goes_on_below_a_shorter_one() {
    let first_text_row =
        |rows: &[Vec<char>], column: usize| rows.iter().position(|r| r.len() > column);
    // 4 rows of text: the knight's 6 rows put it 1 row down, the Trojan's
    // 7 rows too (3 rows to share, the odd one below), the horse's 5 none.
    for (mascot, top) in [(Mascot::Knight, 1), (Mascot::Trojan, 1), (Mascot::Horse, 0)] {
        let (rows, column) = laid_out(mascot, 200);
        assert_eq!(rows.len(), mascot.rows(None).len(), "{mascot:?}");
        assert_eq!(first_text_row(&rows, column), Some(top), "{mascot:?}");
    }
    let (rows, column) = laid_out(Mascot::Horse, 60);
    assert!(rows.len() > 5, "{rows:?}");
    assert_eq!(first_text_row(&rows, column), Some(0));
    for row in &rows[5..] {
        assert!(row[..column].iter().all(|&c| c == ' '), "{row:?}");
    }
}

/// Into a pipe the banner is its text, no mascot. With `NO_COLOR` it
/// keeps bold and dim, no color, and the mascot is its silhouette.
#[test]
fn the_banner_is_plain_where_styles_do_not_show() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, false);
    r.banner(&welcome());
    let shown = tty.err();
    assert!(!shown.contains('\x1b'), "{shown:?}");
    assert!(shown.starts_with("\nhaest "), "{shown:?}");
    assert!(!shown.contains('█'), "{shown:?}");

    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, true).with_no_color(true);
    r.banner(&welcome());
    let shown = tty.err();
    assert!(
        !shown.contains("[3") && !shown.contains("[4"),
        "no colour: {shown:?}"
    );
    assert!(shown.contains("\x1b[1mhaest"), "{shown:?}");
    assert!(shown.contains('█'), "{shown:?}");
}

/// A model or an effort that carries an escape (from `--model`,
/// `HAEST_MODEL` or a config file) is shown inert: nothing the banner
/// writes acts on the terminal.
#[test]
fn the_model_and_the_effort_are_shown_inert() {
    let hostile = Welcome {
        model: "anthropic:x\x1b[2J\x1b[H".into(),
        effort: Some("low\x1b]0;title\x07".into()),
        ..welcome()
    };
    for row in text_rows(&hostile, None) {
        let text = row.text();
        assert!(!text.contains(['\x1b', '\x07']), "{text:?}");
    }
}

/// Where stderr is no terminal (a log), the banner's rows are not folded:
/// no width is known there, so none is made up.
#[test]
fn into_a_pipe_the_banner_rows_are_not_folded() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let home = std::path::Path::new("/nowhere/home");
    let cwd = home.join("a/very/long/working/directory/that/no/terminal/is/narrow/enough/for");
    let place = crate::place::Place::of(cwd, home);
    let line = place.line();
    let mut r = Renderer::new(out, err, false, false)
        .tool_blocks(|| 30)
        .at_place(place);
    r.banner(&welcome());
    let shown = tty.err();
    assert!(
        shown.lines().any(|row| row == line),
        "{line:?} in {shown:?}"
    );
}
