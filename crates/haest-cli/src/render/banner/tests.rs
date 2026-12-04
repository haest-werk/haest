//! The banner: its rows of text, and the two columns it lays them out in
//! beside the mascot at any width.

mod breaks;
mod words;

use super::*;
use crate::render::screen::Tty;

const ALL: [Mascot; 3] = [Mascot::Horse, Mascot::Knight, Mascot::Trojan];

/// A path longer than a row of 100 columns.
const LONG_CWD: &str = "~/projects/haest/.claude/worktrees/g6-mascot/crates/haest-cli/src/render/banner/mascot (wt/g6-mascot)";

/// A path of wide characters, two columns each, longer than a row of 100
/// columns.
const WIDE_CWD: &str = "~/プロジェクト/ハースト/作業ツリー/とても長いディレクトリの名前です/もうひとつの長いディレクトリ (ブランチ)";

/// The art a row's cells are drawn with.
fn art(c: char) -> bool {
    "▀▄█".contains(c)
}

fn welcome() -> Welcome {
    Welcome {
        model: "anthropic:claude-haiku-5-5".into(),
        effort: Some("low".into()),
        workspace: WorkspaceMode::Real,
        restored: 0,
        mascot: Mascot::Knight,
    }
}

/// Each of `parts` is in `row`, after the one before it.
fn in_order(row: &str, parts: &[&str]) -> bool {
    let mut rest = row;
    parts.iter().all(|part| {
        let at = rest.find(part);
        rest = at.map_or("", |at| &rest[at + part.len()..]);
        at.is_some()
    })
}

/// Name and version, then the model with its effort and the workspace,
/// then where, then the hint: each on a row of its own, no session id.
#[test]
fn the_banner_is_short_rows_of_what_the_conversation_is() {
    let rows: Vec<String> = text_rows(&welcome(), Some("~/p/work (main)".into()))
        .iter()
        .map(Line::text)
        .collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert!(
        in_order(&rows[0], &["haest", env!("CARGO_PKG_VERSION")]),
        "{rows:?}"
    );
    let model = ["anthropic:claude-haiku-5-5", "low", "real"];
    assert!(in_order(&rows[1], &model), "{rows:?}");
    assert_eq!(rows[2], "~/p/work (main)");
    assert_eq!(rows[3], HINT);

    let resumed = Welcome {
        effort: None,
        restored: 12,
        ..welcome()
    };
    let rows: Vec<String> = text_rows(&resumed, None).iter().map(Line::text).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    let model = ["anthropic:claude-haiku-5-5", "real", "12"];
    assert!(in_order(&rows[1], &model), "{rows:?}");
    assert!(!rows[1].contains("low"), "{rows:?}");
}

/// The banner's rows at `columns` beside `mascot`, at `cwd`, as the screen
/// shows them; and the column its text starts at. The mascot's cells and
/// the gap are a column each, so a row's text starts at that character.
fn laid_out(mascot: Mascot, columns: usize, cwd: &str) -> (Vec<Vec<char>>, usize) {
    let palette = crate::palette::dark();
    let art = mascot.rows(Some(&palette));
    let text = text_rows(&welcome(), Some(cwd.into()));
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

/// At 100, 60, 40 and 30 columns with a long cwd, of narrow characters or
/// of wide ones, every row of text starts at one column, a folded row's
/// later rows too, and no row goes past the width. The mascot is drawn
/// left of that column, with the gap between, only while the text has 24
/// columns beside it; else the text starts at the left edge.
#[test]
fn every_row_of_text_starts_at_one_column_at_any_width() {
    for (mascot, cwd) in ALL.into_iter().flat_map(|m| [(m, LONG_CWD), (m, WIDE_CWD)]) {
        for columns in [100, 60, 40, 30] {
            let (rows, column) = laid_out(mascot, columns, cwd);
            let at = format!("{mascot:?} at {columns} in {cwd}");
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
    for cwd in [LONG_CWD, WIDE_CWD] {
        let text = text_rows(&welcome(), Some(cwd.into()));
        let whole: String = text.iter().map(|row| squeeze(&row.text())).collect();
        for mascot in ALL {
            for columns in [100, 60, 40, 30] {
                let (rows, column) = laid_out(mascot, columns, cwd);
                let shown: String = rows
                    .iter()
                    .map(|row| squeeze(&row.iter().skip(column).collect::<String>()))
                    .collect();
                assert_eq!(shown, whole, "{mascot:?} at {columns} in {cwd}");
            }
        }
    }
}

/// Each mascot is drawn at the narrowest width that leaves the text
/// [`TEXT_MIN`] columns beside it, and is gone at one column less.
#[test]
fn the_mascot_goes_where_the_text_would_get_less_than_its_least() {
    let text = text_rows(&welcome(), Some(WIDE_CWD.into()));
    for mascot in ALL {
        let picture = mascot.rows(None);
        let drawn = |width: usize| {
            let rows = beside(Some((&picture, mascot.width())), &text, width);
            rows.iter().any(|row| row.text().contains(art))
        };
        let least = mascot.width() + GAP + TEXT_MIN;
        assert!(drawn(least), "{mascot:?} at {least}");
        assert!(!drawn(least - 1), "{mascot:?} at {}", least - 1);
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
        let (rows, column) = laid_out(mascot, 200, LONG_CWD);
        assert_eq!(rows.len(), mascot.rows(None).len(), "{mascot:?}");
        assert_eq!(first_text_row(&rows, column), Some(top), "{mascot:?}");
    }
    let (rows, column) = laid_out(Mascot::Horse, 60, LONG_CWD);
    assert!(rows.len() > 5, "{rows:?}");
    assert_eq!(first_text_row(&rows, column), Some(0));
    for row in &rows[5..] {
        assert!(row[..column].iter().all(|&c| c == ' '), "{row:?}");
    }
}

/// The parameters of every SGR sequence (`ESC [ … m`) in `shown`.
fn sgr(shown: &str) -> Vec<u32> {
    let params = shown.split("\x1b[").skip(1).filter_map(|sequence| {
        let end = sequence.find(|c: char| !(c.is_ascii_digit() || c == ';'))?;
        sequence[end..].starts_with('m').then(|| &sequence[..end])
    });
    let numbers = params.flat_map(|p| p.split(';').map(|n| n.parse().unwrap_or(0)));
    numbers.collect()
}

/// Into a pipe the banner is its text, no mascot. With `NO_COLOR` it
/// keeps bold and dim, no color (no SGR 30 to 49, nor a bright 90 to 107),
/// and the mascot is its silhouette.
#[test]
fn the_banner_is_plain_where_styles_do_not_show() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, false);
    r.banner(&welcome());
    let shown = tty.err();
    assert!(!shown.contains('\x1b'), "{shown:?}");
    assert!(shown.starts_with("\nhaest "), "{shown:?}");
    assert!(!shown.contains(art), "{shown:?}");

    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, true).with_no_color(true);
    r.banner(&welcome());
    let shown = tty.err();
    let params = sgr(&shown);
    assert!(params.contains(&1), "bold is kept: {shown:?}");
    let color = |p: &u32| matches!(p, 30..=49 | 90..=107);
    assert!(
        !params.iter().any(color),
        "no color: {params:?} in {shown:?}"
    );
    assert!(shown.contains(art), "{shown:?}");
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

/// The TUI's rows learn from the banner whether the edits stay in a
/// sandbox: they keep saying it once the banner has scrolled away.
#[test]
fn the_banner_tells_the_panes_rows_of_a_sandbox() {
    let says_sandbox = |workspace| {
        let tty = Tty::default();
        let (out, err) = tty.pipes();
        let mut r = Renderer::new(out, err, false, true);
        r.banner(&Welcome {
            workspace,
            ..welcome()
        });
        let [first, _] = r.pane_rows.footer(100);
        first.spans.iter().any(|s| s.content == "sandbox")
    };
    assert!(says_sandbox(WorkspaceMode::Sandbox));
    assert!(!says_sandbox(WorkspaceMode::Real));
}
