use super::*;

/// Each line ended with Enter is a paragraph, then the one not ended; a
/// blank line typed adds none.
#[test]
fn each_line_typed_ahead_is_a_paragraph_and_the_half_line_comes_last() {
    assert_eq!(text(b"one\n\ntwo\nhalf"), "one\n\ntwo\n\nhalf");
    assert_eq!(text(b"one\n"), "one");
    assert_eq!(text(b""), "");
}

/// A bracketed paste keeps its line ends, on the line it was pasted into;
/// an arrow's escape, an Alt key's and a control byte are no text.
#[test]
fn a_paste_keeps_its_line_ends_and_other_keys_escapes_are_left_out() {
    let typed = b"see \x1b[200~a\nb\x1b[201~ here\nx\x1b[Ay\x1bz\x01!";
    assert_eq!(text(typed), "see a\nb here\n\nxy!");
}
