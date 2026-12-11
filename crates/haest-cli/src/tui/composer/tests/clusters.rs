//! Characters of several code points (grapheme clusters): edited, moved
//! over and drawn whole.

use ratatui_core::{buffer::Buffer, layout::Rect};

use super::*;

/// A flag: two regional indicators.
const FLAG: &str = "\u{1f1f8}\u{1f1ea}";
/// A thumbs up and its skin tone.
const SKIN_TONE: &str = "\u{1f44d}\u{1f3fd}";
/// A family: three emoji joined by ZWJs.
const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
/// `é` as macOS writes a file name (NFD): an `e` and a combining accent.
const ACCENTED: &str = "e\u{301}";
/// Characters a terminal draws as one, each several code points.
const CLUSTERS: [&str; 4] = [FLAG, SKIN_TONE, FAMILY, ACCENTED];

/// Backspace takes the whole character before the caret, never one code
/// point of it: no lone half of a flag, no thumbs up left without its skin
/// tone, no `e` whose accent is gone.
#[test]
fn backspace_takes_a_whole_character() {
    for cluster in CLUSTERS {
        let mut c = Composer::new(None);
        typed(&mut c, &format!("a{cluster}"));
        c.edit(plain(KeyCode::Backspace));
        assert_eq!(c.text(), "a", "{cluster:?}");
    }
}

/// Left, Right, Ctrl+B, Ctrl+F, Delete and Ctrl+D go over a whole
/// character: what is typed next lands beside it, never inside it.
#[test]
fn the_caret_steps_over_a_whole_character() {
    for cluster in CLUSTERS {
        let mut c = Composer::new(None);
        typed(&mut c, &format!("<{cluster}>"));
        c.edit(plain(KeyCode::Left));
        c.edit(plain(KeyCode::Left));
        typed(&mut c, "a");
        c.edit(plain(KeyCode::Right));
        typed(&mut c, "b");
        assert_eq!(
            c.text(),
            format!("<a{cluster}b>"),
            "Left, Right: {cluster:?}"
        );
        c.edit(ctrl('b'));
        c.edit(ctrl('b'));
        typed(&mut c, "c");
        c.edit(ctrl('f'));
        typed(&mut c, "d");
        assert_eq!(
            c.text(),
            format!("<ac{cluster}db>"),
            "Ctrl+B, Ctrl+F: {cluster:?}"
        );
        c.edit(ctrl('b'));
        c.edit(ctrl('b'));
        c.edit(plain(KeyCode::Delete));
        assert_eq!(c.text(), "<acdb>", "Delete: {cluster:?}");
        c.insert(cluster);
        c.edit(plain(KeyCode::Left));
        c.delete();
        assert_eq!(c.text(), "<acdb>", "Ctrl+D: {cluster:?}");
    }
}

/// A path pasted from macOS's Finder writes `é` as `e` and an accent: Left
/// goes over both, so a letter typed there goes before the `e` and the
/// accent stays on it.
#[test]
fn typing_after_left_keeps_an_accent_on_its_letter() {
    let mut c = Composer::new(None);
    c.insert(&format!("caf{ACCENTED}"));
    c.edit(plain(KeyCode::Left));
    typed(&mut c, "f");
    assert_eq!(c.text(), format!("caff{ACCENTED}"));
}

/// Up and Down keep the column as drawn, a CJK character or an emoji two
/// columns wide, and land before a character that covers it.
#[test]
fn up_and_down_keep_the_drawn_column() {
    let mut c = Composer::new(None);
    c.insert("abcd\n日本語\n👍👍👍");
    c.edit(plain(KeyCode::Home));
    c.edit(plain(KeyCode::Right));
    c.edit(plain(KeyCode::Up));
    c.edit(plain(KeyCode::Up));
    typed(&mut c, "|");
    assert_eq!(c.text(), "ab|cd\n日本語\n👍👍👍", "two columns in");
    c.edit(plain(KeyCode::Down));
    typed(&mut c, "|");
    assert_eq!(
        c.text(),
        "ab|cd\n日|本語\n👍👍👍",
        "three columns in: 本 covers it"
    );
    c.edit(plain(KeyCode::Down));
    typed(&mut c, "|");
    assert_eq!(
        c.text(),
        "ab|cd\n日|本語\n👍|👍👍",
        "three columns in: 👍 covers it"
    );
}

/// A character that would end past a row goes to the next row whole, never
/// split there (a flag's two halves, a thumbs up and its skin tone), and
/// the caret after it is as far on as the terminal draws it.
#[test]
fn a_character_goes_to_the_next_row_whole() {
    // Two columns for the prompt, twenty for the text. The caret: after the
    // character on its row, or at the next row's start when it fills one.
    let area = Rect::new(0, 0, 22, 2);
    for cluster in [FLAG, SKIN_TONE] {
        for (lead, caret) in [(17, (21, 0)), (18, (2, 1)), (19, (4, 1))] {
            let mut c = Composer::new(None);
            c.insert(&format!("{}{cluster}", "x".repeat(lead)));
            let mut buf = Buffer::empty(area);
            let at = c.layout(22).render(area, &mut buf);
            let drawn: Vec<&str> = (0..2)
                .flat_map(|y| (2..22).map(move |x| (x, y)))
                .map(|cell| buf[cell].symbol())
                .filter(|symbol| !symbol.is_ascii())
                .collect();
            assert_eq!(drawn, [cluster], "{cluster:?} after {lead} columns");
            assert_eq!((at.x, at.y), caret, "{cluster:?} after {lead} columns");
        }
    }
}

/// An emoji the terminal sends a code point at a time (the emoji picker)
/// goes in whole in the middle of the text too, where its first code points
/// join what follows them for a moment: the caret stays after what was
/// typed.
#[test]
fn a_character_typed_a_code_point_at_a_time_goes_in_whole() {
    for (cluster, after) in [(FLAG, "\u{1f1eb}\u{1f1ee}"), (FAMILY, "\u{1f44d}")] {
        let mut c = Composer::new(None);
        c.insert(after);
        c.edit(plain(KeyCode::Home));
        typed(&mut c, cluster);
        assert_eq!(c.text(), format!("{cluster}{after}"), "{cluster:?}");
    }
}

/// A deletion that puts the two halves of a character side by side (a line
/// that ends in `e` joined to one that starts with an accent) leaves the
/// caret after the character they make: Backspace takes it whole.
#[test]
fn a_deletion_that_joins_a_character_leaves_the_caret_after_it() {
    let mut c = Composer::new(None);
    c.insert("cafe\n\u{301}!");
    c.edit(ctrl('a'));
    c.edit(plain(KeyCode::Backspace));
    assert_eq!(c.text(), format!("caf{ACCENTED}!"));
    c.edit(plain(KeyCode::Backspace));
    assert_eq!(c.text(), "caf!");
}

/// A line that ends in a CR and a newline (one character; a history entry
/// can hold one) ends before both: Ctrl+E, and Down past the end of the
/// line below, never stop between the two.
#[test]
fn a_line_ending_in_cr_lf_ends_before_both() {
    let mut c = Composer::new(None);
    c.remember("abcdef\nab\r\nc");
    c.edit(plain(KeyCode::Up));
    c.edit(plain(KeyCode::Up));
    c.edit(ctrl('e'));
    typed(&mut c, "!");
    assert_eq!(c.text(), "abcdef\nab!\r\nc", "Ctrl+E");
    c.edit(plain(KeyCode::Up));
    c.edit(ctrl('e'));
    c.edit(plain(KeyCode::Down));
    typed(&mut c, "?");
    assert_eq!(c.text(), "abcdef\nab!?\r\nc", "Down past the line's end");
}

/// A word motion never stops between a space and an accent written on it.
#[test]
fn a_word_motion_never_stops_inside_a_character() {
    let mut c = Composer::new(None);
    c.insert("say \u{301}hi");
    c.edit(key(KeyCode::Char('b'), KeyModifiers::ALT));
    typed(&mut c, "o");
    assert_eq!(c.text(), "say \u{301}ohi");
}
