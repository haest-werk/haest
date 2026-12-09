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

/// Round 2 UI N1: a lone Esc is no text, and takes nothing after it with
/// it: the line end after it still ends the line. An Alt key (Esc and a
/// key) is left out whole.
#[test]
fn a_lone_esc_takes_nothing_after_it() {
    assert_eq!(text(b"one\x1b\ntwo"), "one\n\ntwo");
    assert_eq!(text(b"one\x1b"), "one");
    assert_eq!(text(b"a\x1bbc"), "ac");
    assert_eq!(text(b"x\x1b\x1b[Ay"), "xy");
}

/// Round 3 UI N4: the keys that send `ESC O` and a final byte (F1-F4,
/// keypad keys, arrows in application cursor mode) are no text either: F1
/// (`ESC O P`) left a "P" behind, read as Alt+O and then a P typed.
#[test]
fn an_ss3_key_leaves_nothing_behind() {
    assert_eq!(text(b"a\x1bOPb"), "ab");
    assert_eq!(text(b"a\x1bOAb\x1bOSc"), "abc");
    assert_eq!(text(b"one\x1bO\ntwo"), "one\n\ntwo");
}
