//! The human's turn on the screen.

mod turns;

use super::*;
use crate::render::screen::Tty;

fn texts(rows: &[Line]) -> Vec<String> {
    rows.iter().map(Line::text).collect()
}

/// A turn is a bar the block's width: the accent's `❯` first, every span
/// on the bar's tint.
#[test]
fn the_humans_turn_is_a_bar_led_by_the_accents_prompt() {
    let dark = palette::dark();
    let rows = echo_rows("hello", 20, &dark);
    assert_eq!(texts(&rows), [format!("❯ hello{:13}", "")]);
    let lead = &rows[0].spans[0];
    assert_eq!(lead.style.fg, Some(dark.accent));
    let all = rows.iter().flat_map(|r| &r.spans);
    assert!(all.clone().all(|s| s.style.bg == Some(dark.bar.on)));
}

/// A long turn, and one of several lines, goes on under its first row's
/// text, every row as wide as the bar.
#[test]
fn a_long_turn_goes_on_under_its_first_rows_text() {
    let rows = echo_rows("one two three four\nfive", 12, &palette::dark());
    let texts = texts(&rows);
    assert!(texts.len() >= 3, "{texts:?}");
    assert!(texts[0].starts_with("❯ one"), "{texts:?}");
    assert!(texts[1..].iter().all(|t| t.starts_with("  ")), "{texts:?}");
    assert!(rows.iter().all(|r| r.width() == 12), "{texts:?}");
    assert_eq!(texts.last().unwrap().trim(), "five");
}

/// The rows rustyline's prompt took, as it lays them out: a row filled to
/// the last column pushes the caret onto the next; a character too wide
/// for what is left of a row starts the next.
#[test]
fn the_prompts_rows_are_rustylines() {
    assert_eq!(prompt_rows("", 80), 1);
    assert_eq!(prompt_rows("hi", 80), 1);
    assert_eq!(prompt_rows(&"x".repeat(77), 80), 1);
    assert_eq!(prompt_rows(&"x".repeat(78), 80), 2);
    assert_eq!(prompt_rows(&"x".repeat(79), 80), 2);
    assert_eq!(prompt_rows("a\nb", 80), 2);
    assert_eq!(prompt_rows("あ", 4), 2);
    assert_eq!(prompt_rows("aあ", 4), 2);
    assert_eq!(prompt_rows(&"x".repeat(200), 80), 3);
}

/// A renderer at a terminal, its turn echoed, as `Renderer::terminal` sets
/// one up there; `no_color` as `NO_COLOR` says.
fn at_a_terminal(
    tty: &Tty,
    no_color: bool,
) -> Renderer<super::super::screen::Pipe, super::super::screen::Pipe> {
    let (out, err) = tty.pipes();
    Renderer::new(out, err, false, true)
        .with_no_color(no_color)
        .with_echo(true)
}

/// In the line mode the turn takes the place of the rows the prompt left,
/// a block like any other: a blank row before it, and before the next
/// prompt.
#[test]
fn the_line_prompts_rows_are_drawn_again_as_the_turn() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false);
    let (mut rustyline, _) = tty.pipes();
    r.note(super::super::Tone::Dim, "before");
    r.prompt_opens(None);
    rustyline.write_all(b"\xe2\x9d\xaf first\n").unwrap();
    r.prompt_closes(Some("first"));
    r.prompt_opens(None);
    rustyline.write_all(b"\xe2\x9d\xaf second\n").unwrap();
    r.prompt_closes(Some("second"));
    let rows: Vec<String> = tty.rows().iter().map(|r| r.trim_end().to_owned()).collect();
    assert_eq!(rows, ["before", "", "❯ first", "", "❯ second"]);
    assert!(
        tty.err().contains("\x1b[48;"),
        "on the bar: {:?}",
        tty.err()
    );
}

/// A line taken before rustyline drew anything (typed ahead at the
/// prompt's open) erases no rows: the row above the cursor is the
/// turn's last, not the prompt's, and the taken line is drawn as the
/// human's turn where the cursor is.
#[test]
fn a_taken_line_erases_no_transcript_row() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false);
    r.note(super::super::Tone::Dim, "before");
    r.prompt_opens(None);
    r.prompt_closes_undrawn("steer");
    let rows: Vec<String> = tty.rows().iter().map(|r| r.trim_end().to_owned()).collect();
    assert_eq!(rows, ["before", "", "❯ steer"]);
}

/// An empty line leaves nothing of the prompt's row.
#[test]
fn an_empty_line_leaves_nothing() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, false);
    let (mut rustyline, _) = tty.pipes();
    r.note(super::super::Tone::Dim, "before");
    r.prompt_opens(None);
    rustyline.write_all("❯ \n".as_bytes()).unwrap();
    r.prompt_closes(Some("  "));
    assert_eq!(tty.rows(), ["before"]);
}

/// With `NO_COLOR` the turn is `❯ text`: no color, no bar's padding.
#[test]
fn with_no_color_the_turn_is_plain() {
    let tty = Tty::default();
    let mut r = at_a_terminal(&tty, true);
    r.echo("hi there");
    assert_eq!(tty.err(), "\n❯ hi there\n");
}

/// Where stderr is no terminal the human's turn is not drawn: the prompt's
/// own line is what shows.
#[test]
fn where_escapes_do_not_show_the_turn_is_not_drawn() {
    let tty = Tty::default();
    let (out, err) = tty.pipes();
    let mut r = Renderer::new(out, err, false, false);
    r.prompt_opens(None);
    r.prompt_closes(Some("hi"));
    r.echo("hi");
    assert_eq!(tty.err(), "");
}
