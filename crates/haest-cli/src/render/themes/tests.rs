//! `/theme`'s list and sample on the screen. Never in a palette of its own
//! making: the palette is the whole process's, and other tests draw in it.

use std::path::{Path, PathBuf};

use super::*;

/// Every theme there is, with one of the human's own.
fn listed() -> Vec<Listed> {
    let mut list = palette::list(Path::new("/nowhere"));
    list.push(Listed {
        name: "Mine".into(),
        source: Source::File(PathBuf::from("/c/themes/Mine.tmTheme")),
    });
    list
}

/// The numbers a row of the list shows, in order: each cell is a number
/// and a name with no space in it (a name may be a number: `1337`).
fn numbers(row: &Line) -> Vec<usize> {
    row.text()
        .split_whitespace()
        .step_by(2)
        .map(|w| w.parse().unwrap())
        .collect()
}

/// `text` sets a color somewhere: an SGR sequence with a foreground or a
/// background in it (30 to 49, 90 to 107), not a modifier alone.
fn colors(text: &str) -> bool {
    text.split("\x1b[").skip(1).any(|seq| {
        let Some((params, _)) = seq.split_once('m') else {
            return false;
        };
        params
            .split(';')
            .filter_map(|p| p.parse::<u16>().ok())
            .any(|p| (30..=49).contains(&p) || (90..=107).contains(&p))
    })
}

/// Every theme once, numbered from 1 down each column, in as many columns
/// as the width holds, none wider than it; the one drawn in now in its own
/// style.
#[test]
fn the_list_numbers_every_theme_down_columns_that_fit() {
    let list = listed();
    let marked = Style::fg(markdown::Color::Cyan);
    let rows = grid(&list, 80, |l| {
        if l.name == "dracula" {
            marked
        } else {
            Style::default()
        }
    });
    assert!(
        rows.len() > 1 && rows.len() < list.len(),
        "{} rows",
        rows.len()
    );
    assert!(rows.iter().all(|r| r.width() <= 80));
    let height = rows.len();
    for (r, row) in rows.iter().enumerate() {
        let want: Vec<usize> = (r..list.len()).step_by(height).map(|i| i + 1).collect();
        assert_eq!(numbers(row), want, "row {r}");
    }
    for (i, l) in list.iter().enumerate() {
        let row = &rows[i % height];
        let span = row.spans.iter().find(|s| s.text.ends_with(&l.name));
        let span = span.unwrap_or_else(|| panic!("{} not in {:?}", l.name, row.text()));
        let want = if l.name == "dracula" {
            marked
        } else {
            Style::default()
        };
        assert_eq!(span.style, want, "{}", l.name);
    }
    let one = grid(&list, 10, |_| Style::default());
    assert_eq!(one.len(), list.len(), "one column where no two fit");
}

/// A name is as wide as the columns it takes on the screen: one of wide
/// letters, fewer of them than the longest name has, still fits its column.
#[test]
fn a_wide_name_is_measured_by_the_columns_it_takes() {
    let mut list = palette::list(Path::new("/nowhere"));
    list.push(Listed {
        name: "\u{30c6}\u{30fc}\u{30de}".repeat(5),
        source: Source::File(PathBuf::from("/c/themes/wide.tmTheme")),
    });
    for width in [60, 80, 100, 120] {
        let rows = grid(&list, width, |_| Style::default());
        let widest = rows.iter().map(Line::width).max().unwrap();
        assert!(widest <= width, "{widest} columns in {width}");
    }
}

/// The theme drawn in now is the one name in the accent, bold; the
/// human's own are named after the list, with where they are.
#[test]
fn the_list_marks_the_theme_drawn_in_now() {
    let accent = markdown::Color::Magenta;
    let rows = listing(&listed(), "dracula", "~/.config/haest/themes", 80, accent);
    let marked = Style::fg(accent).add(Modifier::BOLD);
    let spans = rows.iter().flat_map(|r| &r.spans);
    let styled: Vec<&Span> = spans.filter(|s| s.style == marked).collect();
    assert_eq!(styled.len(), 1, "{styled:?}");
    assert!(styled[0].text.ends_with(" dracula"), "{styled:?}");
    let last = rows.last().unwrap().text();
    assert!(last.contains("~/.config/haest/themes") && last.contains("Mine"));
}

/// The list goes to stderr with what it says of the human's own themes
/// after it; through a pipe, as text alone.
#[test]
fn the_list_names_the_humans_own_themes_and_where_they_go() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, false, false).tool_blocks(|| 60);
    r.themes(&listed(), "ansi", "/c/themes");
    let theirs = palette::list(Path::new("/nowhere"));
    r.themes(&theirs, "ansi", "/c/themes");
    drop(r);
    let err = String::from_utf8(err).unwrap();
    assert!(out.is_empty());
    assert!(!err.contains('\x1b'), "{err:?}");
    for name in ["ansi", "catppuccin-mocha", "github", "Mine"] {
        assert!(err.contains(name), "{name} in {err}");
    }
    assert_eq!(err.matches("/c/themes").count(), 2, "{err}");
}

/// The sample is an exchange drawn as haest draws one: the human's turn,
/// the answer's code, an edit's diff and a command that failed; in color
/// where it shows, its text alone through a pipe, and no color under
/// `NO_COLOR`.
#[test]
fn the_sample_is_an_exchange_in_the_palette() {
    let drawn = |color: bool, no_color: bool| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        Renderer::new(&mut out, &mut err, false, color)
            .with_no_color(no_color)
            .tool_blocks(|| 60)
            .sample();
        assert!(out.is_empty());
        String::from_utf8(err).unwrap()
    };
    let plain = drawn(false, false);
    for part in [TURN, "fn greet", FILE, "Helo", "cargo test", "E0425"] {
        assert!(plain.contains(part), "{part} in {plain}");
    }
    assert!(!plain.contains('\x1b'), "{plain:?}");
    let colored = drawn(true, false);
    assert!(colored.contains("\x1b[") && colored.contains(FILE));
    assert!(colors(&colored));
    let no_color = drawn(true, true);
    assert!(
        no_color.contains("\x1b[") && !colors(&no_color),
        "{no_color:?}"
    );
    let shows = |color: bool, no_color: bool| {
        Renderer::new(Vec::new(), Vec::new(), false, color)
            .with_no_color(no_color)
            .shows_color()
    };
    assert!(shows(true, false));
    assert!(!shows(false, false) && !shows(true, true));
}
