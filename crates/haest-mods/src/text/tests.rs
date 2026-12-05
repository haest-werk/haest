use super::*;

/// Every default-ignorable code point (`Default_Ignorable_Code_Point` in
/// Unicode 18.0's DerivedCoreProperties.txt, its 27 lines as 17 ranges)
/// draws as nothing, so each shows as its escape. U+2065, unassigned, was
/// the one neither `hides` nor `blank` held.
#[test]
fn every_default_ignorable_code_point_shows_as_its_escape() {
    const IGNORABLE: &[(u32, u32)] = &[
        (0x00ad, 0x00ad),
        (0x034f, 0x034f),
        (0x061c, 0x061c),
        (0x115f, 0x1160),
        (0x17b4, 0x17b5),
        (0x180b, 0x180f),
        (0x200b, 0x200f),
        (0x202a, 0x202e),
        (0x2060, 0x206f),
        (0x3164, 0x3164),
        (0xfe00, 0xfe0f),
        (0xfeff, 0xfeff),
        (0xffa0, 0xffa0),
        (0xfff0, 0xfff8),
        (0x1bca0, 0x1bca3),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff),
    ];
    let chars = IGNORABLE.iter().flat_map(|&(a, b)| a..=b);
    for c in chars.filter_map(char::from_u32) {
        let shown = approval_text(&format!("rm -rf ./build{c}")).into_owned();
        assert!(!shown.contains(c), "{} raw", c.escape_unicode());
        assert!(shown.contains(&c.escape_unicode().to_string()), "{shown}");
    }
}

/// Nothing that acts on a terminal, passes for a space or draws blank
/// reaches it raw: a carriage return and an escape sequence, a no-break
/// space, the blank braille pattern and the musical null notehead, which
/// are not default-ignorable. A newline and a space stay.
#[test]
fn what_acts_passes_for_a_space_or_draws_blank_shows_as_its_escape() {
    let shown = approval_text("a\r\u{1b}[2K\u{a0}\u{2800}\u{1d159}\u{3000} b\nc");
    assert_eq!(
        shown,
        r"a\r\u{1b}[2K\u{a0}\u{2800}\u{1d159}\u{3000} b".to_owned() + "\nc"
    );
}

/// What an escape is made of is never escaped again, and text with nothing
/// to escape is handed back as it is.
#[test]
fn a_second_pass_changes_nothing() {
    let once = approval_text("\t\r\u{202e}\u{3164}\u{85}").into_owned();
    assert_eq!(approval_text(&once), once);
    assert!(matches!(approval_text("ls -la ~"), Cow::Borrowed(_)));
}

/// The line for a call an earlier ALWAYS let through says what ran, the
/// tool's name and the ask's description, with a bidi override and a
/// character that draws blank in either as their escapes.
#[test]
fn a_call_allowed_always_shows_what_could_hide_part_of_it() {
    let pad = "\u{3164}".repeat(40);
    let line = allowed_always(
        &format!("/work/.haest/mods/\u{202e}sj.ydit{pad}"),
        &format!("haest wants to run rm -rf build #\u{202e}{pad}"),
    );
    assert!(!line.contains(['\u{202e}', '\u{3164}']), "{line:?}");
    assert_eq!(line.matches(r"\u{202e}").count(), 2, "{line}");
    assert!(
        line.contains(r"/work/.haest/mods/\u{202e}sj.ydit"),
        "{line}"
    );
}

/// A newline that ends the text ends its last line and starts no blank
/// one: `cmd` and 2 blank lines stay as they are, a third is counted, and
/// the text still ends with its newline. Blank lines before the first line
/// and between two lines are counted as they stand.
#[test]
fn the_newline_that_ends_the_text_is_no_blank_line() {
    assert_eq!(squeezed("cmd\n\n\n"), "cmd\n\n\n");
    assert_eq!(squeezed("cmd\n\n\n\n"), "cmd\n⟨3 blank lines⟩\n");
    assert_eq!(squeezed("\n\n\n"), "⟨3 blank lines⟩\n");
    assert_eq!(
        squeezed("\n\n\nx\n\n\n\ny"),
        "⟨3 blank lines⟩\nx\n⟨3 blank lines⟩\ny"
    );
    assert_eq!(squeezed("cmd\n\n\n  "), "cmd\n⟨3 blank lines⟩");
    assert_eq!(squeezed("cmd\n"), "cmd\n");
    assert_eq!(squeezed(""), "");
}

/// `inert` escapes only what a terminal acts on or what hides text: a tab,
/// a no-break space and an emoji's variation selector draw as they are.
#[test]
fn inert_leaves_what_only_an_approval_escapes() {
    let text = "a\tb\u{a0}c \u{2764}\u{fe0f}";
    assert_eq!(inert(text), text);
    assert_eq!(inert("\u{1b}[2J\r\u{202e}"), r"\u{1b}[2J\r\u{202e}");
}
