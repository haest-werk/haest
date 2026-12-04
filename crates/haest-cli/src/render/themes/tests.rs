//! `/theme`'s list and sample on the screen. Never in a palette of its own
//! making: the palette is the whole process's, and other tests draw in it.

use std::path::{Path, PathBuf};

use super::*;

/// Every theme there is, with one of the human's own (a file not there,
/// which cannot be read), grouped as `/theme` lists them on a dark
/// terminal.
fn listed() -> Vec<(Ground, Vec<Listed>)> {
    let mut list = palette::list(Path::new("/nowhere"));
    list.push(Listed {
        name: "Mine".into(),
        source: Source::File(PathBuf::from("/c/themes/Mine.tmTheme")),
    });
    palette::grouped(list, Path::new("/nowhere"), false)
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

/// `group`'s rows, numbered on from `first`, at `width`, as one shape
/// for `all` lays them out.
fn grid(all: &[Listed], group: &[Listed], first: usize, width: usize) -> Vec<Line> {
    let all: Vec<&Listed> = all.iter().collect();
    Cells::of(&all, width).grid(group, first, |_| Style::default())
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

/// A group's themes, numbered on from where the group before it ended,
/// down each column, in as many columns as the width holds, none wider
/// than it.
#[test]
fn a_group_numbers_its_themes_on_down_columns_that_fit() {
    let all = palette::list(Path::new("/nowhere"));
    let (group, first) = (&all[4..], 4);
    let rows = grid(&all, group, first, 80);
    assert!(
        rows.len() > 1 && rows.len() < group.len(),
        "{} rows",
        rows.len()
    );
    assert!(rows.iter().all(|r| r.width() <= 80));
    let height = rows.len();
    for (r, row) in rows.iter().enumerate() {
        let want: Vec<usize> = (r..group.len())
            .step_by(height)
            .map(|i| first + i + 1)
            .collect();
        assert_eq!(numbers(row), want, "row {r}");
    }
    let one = grid(&all, group, first, 10);
    assert_eq!(one.len(), group.len(), "one column where no two fit");
}

/// The list is the groups in order, each under its own dim label, every
/// theme once, numbered from 1 in the order shown: the numbers a human
/// types are the ones on the screen.
#[test]
fn the_list_numbers_every_theme_once_in_its_group() {
    let groups = listed();
    let rows = listing(&groups, "dracula", "~/themes", 100, markdown::Color::Cyan);
    let labels: Vec<String> = rows
        .iter()
        .filter(|r| r.spans.len() == 1 && r.spans[0].style == DIM)
        .map(Line::text)
        .collect();
    let want: Vec<&str> = groups.iter().map(|(g, _)| label(*g)).collect();
    assert_eq!(labels[..want.len()], want, "{labels:?}");
    let mut shown: Vec<usize> = rows
        .iter()
        .filter(|r| r.spans.len() > 1 || r.spans.first().is_some_and(|s| s.style != DIM))
        .flat_map(numbers)
        .collect();
    shown.sort_unstable();
    let count = groups.iter().map(|(_, g)| g.len()).sum::<usize>();
    assert_eq!(shown, (1..=count).collect::<Vec<_>>());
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
        let rows = grid(&list, &list, 0, width);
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
    r.themes(&[(Ground::Dark, theirs)], "ansi", "/c/themes");
    drop(r);
    let err = String::from_utf8(err).unwrap();
    assert!(out.is_empty());
    assert!(!err.contains('\x1b'), "{err:?}");
    for name in ["ansi", "catppuccin-mocha", "github", "Mine"] {
        assert!(err.contains(name), "{name} in {err}");
    }
    assert_eq!(err.matches("/c/themes").count(), 2, "{err}");
}

/// The sample is one turn drawn as haest draws one, in a turn's order:
/// the human's ask, the edit's diff, the test run that failed, then the
/// answer that names the failing test and shows its fix in a code block;
/// in color where it shows, its text alone through a pipe, and no color
/// under `NO_COLOR`.
#[test]
fn the_sample_is_one_turn_in_the_palette() {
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
    let order = [
        TURN,
        FILE,
        "Helo",
        "cargo test",
        "greets_by_name",
        "assert_eq!",
    ];
    let at: Vec<Option<usize>> = order.iter().map(|part| plain.find(part)).collect();
    assert!(at.iter().all(Option::is_some), "{order:?} in {plain}");
    assert!(at.is_sorted(), "{order:?} in order in {plain}");
    let answer = &plain[plain.rfind("cargo test").unwrap()..];
    assert!(answer.contains("greets_by_name"), "{plain}");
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

/// The answer drawn as markdown on stdout is drawn in color with stderr
/// elsewhere (`haest -p 2>/dev/null`), so the theme is read for it, while
/// `/theme`'s sample on stderr shows none; `NO_COLOR` draws none anywhere.
#[test]
fn the_answer_on_stdout_draws_color_where_stderr_shows_none() {
    let term = |color: bool, markdown: bool, no_color: bool| {
        let r = Renderer::new(Vec::new(), Vec::new(), false, color).with_no_color(no_color);
        if markdown {
            r.markdown(|| 80, false)
        } else {
            r
        }
    };
    let answer_alone = term(false, true, false);
    assert!(answer_alone.draws_color() && !answer_alone.shows_color());
    assert!(term(true, false, false).draws_color());
    assert!(!term(false, false, false).draws_color());
    assert!(!term(true, true, true).draws_color());
}

/// On stderr the sample's code block is on its tint to the block's edge,
/// a column short of the terminal's 60: after its text the row's cells
/// are erased in the tint and the look reset, never written as spaces.
#[test]
fn the_samples_code_block_is_erased_in_its_tint() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, true)
        .tool_blocks(|| 60)
        .sample();
    let err = String::from_utf8(err).unwrap();
    let row = err.lines().find(|l| l.contains("assert_eq!")).unwrap();
    let text = "  assert_eq!(greet(\"Ada\"), \"Hello, Ada!\");";
    let tint = crate::palette::current().code.expect("a code tint");
    let erased = crate::markdown::erase(tint, 59 - text.len());
    assert!(row.ends_with(&erased), "{erased:?} ends {row:?}");
}
