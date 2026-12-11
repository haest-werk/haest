use super::*;

/// The draft after each of `back` (place in the order sent, text) is put
/// back in turn, one reply each, and where a caret first at `caret` ends.
fn put_back(draft: &str, caret: usize, back: &[(u64, &str)]) -> (String, usize) {
    let (mut draft, mut caret) = (draft.to_owned(), caret);
    let mut given = GivenBack::default();
    for (sent, text) in back {
        let (at, put) = given.place(&draft, *sent, text);
        draft.insert_str(at, &put);
        if caret >= at {
            caret += put.len();
        }
    }
    (draft, caret)
}

/// T57 B8: texts that come back in replies of their own go in in the order
/// they were sent, whichever reply came first, ahead of the draft, the
/// caret still where the human was in it.
#[test]
fn texts_given_back_in_separate_replies_keep_the_order_sent() {
    for back in [[(1, "A"), (2, "B")], [(2, "B"), (1, "A")]] {
        assert_eq!(
            put_back("draft", 2, &back),
            ("A\n\nB\n\ndraft".to_owned(), "A\n\nB\n\n".len() + 2),
            "{back:?}"
        );
    }
    let three = [(3, "C"), (1, "A"), (2, "B")];
    assert_eq!(put_back("", 0, &three).0, "A\n\nB\n\nC");
}

/// With nothing written, the text alone, the caret at its end.
#[test]
fn into_an_empty_draft_the_text_alone() {
    assert_eq!(put_back("", 0, &[(1, "A")]), ("A".to_owned(), 1));
}

/// A draft that no longer opens with what was put back (the human sent it
/// or changed it) starts afresh: the next text goes in front of it all.
#[test]
fn a_draft_the_human_changed_starts_afresh() {
    let mut given = GivenBack::default();
    let (at, put) = given.place("", 2, "B");
    let mut draft = String::new();
    draft.insert_str(at, &put);
    draft.insert(0, 'x');
    let (at, put) = given.place(&draft, 3, "C");
    draft.insert_str(at, &put);
    assert_eq!(draft, "C\n\nxB");
}

/// Byte offsets, so a draft and texts in more than one byte a character
/// keep the caret on a character boundary.
#[test]
fn offsets_are_bytes_in_a_unicode_draft() {
    let (draft, caret) = put_back("héllo", "hé".len(), &[(2, "två"), (1, "ett")]);
    assert_eq!(draft, "ett\n\ntvå\n\nhéllo");
    assert!(draft.is_char_boundary(caret));
    assert_eq!(&draft[caret..], "llo");
}

/// An empty text puts nothing.
#[test]
fn an_empty_text_puts_nothing() {
    assert_eq!(put_back("draft", 1, &[(1, "")]), ("draft".to_owned(), 1));
}
