//! The comparison's own parts: what a terminal shows of the bytes, cell by
//! cell; what is masked as changing from run to run (and nothing more);
//! where what the keys did starts; and how a difference reads.

use crate::support::FOOTER;
use crate::support::two_ways::screen::{
    Row, Screen, diff::difference, drawn, from_the_first_line_typed, masks::steady,
};

/// What a terminal shows of `bytes`, as text.
fn shown(bytes: &str) -> String {
    Screen::of(bytes.as_bytes()).text()
}

/// The rows a terminal shows of `bytes`, steady.
fn masked(bytes: &str) -> Vec<Row> {
    steady(Screen::of(bytes.as_bytes()), &[]).rows
}

#[test]
fn a_terminal_shows_what_was_written_and_moved_over() {
    // Written, the cursor back over it, the row erased and written again.
    assert_eq!(shown("first\r\x1b[2Ksecond\r\n\r\n"), "second");
    assert_eq!(shown("a  \r\nb\r\n\r\n"), "a\nb");
    // Blanks on a background show.
    assert_eq!(shown("a\x1b[41m  \x1b[0m"), "a  ");
}

#[test]
fn a_cell_is_compared_by_its_look_and_the_cursor_by_where_it_is() {
    let bold = Screen::of(b"\x1b[1mbold\x1b[0m");
    let plain = Screen::of(b"bold");
    assert_eq!(bold.text(), plain.text());
    assert_ne!(bold, plain);
    assert_ne!(Screen::of(b"ab"), Screen::of(b"ab\x1b[D"));
    assert_ne!(Screen::of(b"ab"), Screen::of(b"ab\x1b[?25l"));
}

#[test]
fn a_frame_still_drawn_is_not_shown_and_what_follows_the_last_one_is() {
    assert_eq!(drawn(b"one\x1b[?2026htwo"), b"one");
    let after = b"\x1b[?2026hone\x1b[?2026l bye";
    assert_eq!(drawn(after), after);
    assert_eq!(
        drawn(b"\x1b[?2026ha\x1b[?2026l\x1b[?2026hb"),
        b"\x1b[?2026ha\x1b[?2026l"
    );
}

#[test]
fn a_turns_clock_is_masked_and_the_rest_of_its_footer_is_not() {
    let footer = |took, time| format!("{FOOTER}{took} · done {time} · 10 in / 2 out");
    assert_eq!(
        masked(&footer("0.0s", "12:29")),
        masked(&footer("1.6s", "12:30"))
    );
    let more = footer("0.0s", "12:29").replace("10 in", "11 in");
    assert_ne!(masked(&footer("0.0s", "12:29")), masked(&more));
}

#[test]
fn a_tool_calls_time_is_gone_whether_shown_or_not_and_its_input_is_not() {
    assert_eq!(
        masked("✗ Bash(sleep 29) · 1.6s"),
        masked("✗ Bash(sleep 29)")
    );
    assert_ne!(
        masked("✗ Bash(sleep 29) · 1.6s"),
        masked("✗ Bash(sleep 28) · 1.6s")
    );
    let text = |bytes: &str| steady(Screen::of(bytes.as_bytes()), &[]).text();
    assert_eq!(text("● Bash(echo a · b)"), "● Bash(echo a · b)");
}

#[test]
fn a_spinners_phase_and_clock_are_masked_and_what_runs_is_not() {
    let row = |phase, took| format!("{phase} Bash sleep 29s {took} · Ctrl+C to stop");
    assert_eq!(masked(&row('⠋', "1s")), masked(&row('⠙', "2m 05s")));
    assert_eq!(masked(&row('⠋', "1s")), masked(&row('⠙', "1h 02m")));
    let other = row('⠋', "1s").replace("29s", "28s");
    assert_ne!(masked(&row('⠋', "1s")), masked(&other));
    // The key had no room: the clock is last.
    assert_eq!(masked("⠋ Bash sleep 29 1s"), masked("⠙ Bash sleep 29 12s"));
    // A row padded with the blank braille pattern is no spinner's.
    assert_ne!(masked("\u{2800} 1s"), masked("\u{2800} 2s"));
}

#[test]
fn session_ids_and_the_mascot_beside_the_banner_are_masked() {
    let uuid = "f126a3e7-0845-44dd-8b77-fb87ed23276a";
    let text =
        |bytes: &str, known: &[(String, &str)]| steady(Screen::of(bytes.as_bytes()), known).text();
    assert_eq!(
        text(&format!("haest --resume {uuid}"), &[]),
        "haest --resume <id>"
    );
    let id = [("b005e606".to_owned(), "<id>")];
    assert_eq!(text("Detached from b005e606.", &id), "Detached from <id>.");
    // As haest draws it: a blank row, the banner, a blank row.
    let banner = |art: &str, version| format!("\r\n{art}  haest {version}\r\n\r\n");
    assert_eq!(
        masked(&banner(" ▄█▄█▄ ", "0.11.1")),
        masked(&banner("  ▀ ▀   ▀ ▀    ", "0.11.1"))
    );
    assert_ne!(
        masked(&banner(" ▄█▄█▄ ", "0.11.1")),
        masked(&banner(" ▄█▄█▄ ", "0.11.2"))
    );
    // Past the banner, a block glyph is compared.
    let later = |glyph| format!("{}later {glyph}", banner("▄█", "0.11.1"));
    assert_ne!(masked(&later('▄')), masked(&later('▀')));
    // A taller mascot: its rows of art alone are gone, and the cursor
    // under them is where it is under a shorter one.
    let steady_of = |bytes: &str| steady(Screen::of(bytes.as_bytes()), &[]);
    assert_eq!(
        steady_of("\r\n ▄█▄  haest 0.11.1\r\n ▀▀▀\r\n\r\n❯ "),
        steady_of("\r\n ▄█▄█  haest 0.11.1\r\n\r\n❯ ")
    );
}

#[test]
fn what_the_keys_did_starts_at_the_first_line_typed() {
    let screen = Screen::of("banner\r\n❯\r\n❯ say hello\r\n\r\n● Hello\r\n❯ ".as_bytes());
    let cut = from_the_first_line_typed(screen);
    assert_eq!(cut.text(), "❯ say hello\n\n● Hello\n❯");
    assert_eq!(cut.cursor, Some((3, 2)));
    let untyped = Screen::of("banner\r\n❯ ".as_bytes());
    assert_eq!(from_the_first_line_typed(untyped.clone()), untyped);
}

#[test]
fn a_difference_says_which_cells_differ_and_how() {
    let one = Screen::of(b"same\r\nsome \x1b[1;32mbold\x1b[0m words");
    let two = Screen::of(b"same\r\nsome bold words");
    let said = difference(&one, &two);
    assert!(said.contains("the screens differ from row 2:"), "{said}");
    assert!(said.contains("\n              │     ^^^^\n"), "{said}");
    let look = "columns 6-9 (\"bold\"): one process fg 2, bold; attached plain";
    assert!(said.contains(look), "{said}");
    assert!(said.contains(">  2 │some bold words"), "{said}");
    // Rows that say otherwise: the marker, and no look of a cell that
    // happens to match.
    let said = difference(&Screen::of(b"\x1b[1ma\x1b[0mbc"), &Screen::of(b"abd"));
    assert!(said.contains("\n              │^ ^\n"), "{said}");
    assert!(!said.contains("columns"), "{said}");
}
