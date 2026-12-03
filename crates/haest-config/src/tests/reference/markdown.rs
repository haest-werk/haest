//! `docs/settings.md` as its reader sees it: parsed as CommonMark, every `<`
//! reads as itself, in prose and in a code span alike.

use pulldown_cmark::{Event, Parser};

use super::{DEFS, Def, INTRO, help, reference};

/// The text a reader of `markdown` sees, after checking that none of it is an
/// `&lt;` shown as it is and nothing reads as a tag. The only HTML is
/// [`INTRO`]'s comment.
fn seen(markdown: &str) -> String {
    let mut seen = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Text(text) | Event::Code(text) => {
                assert!(!text.contains("&lt;"), "shows `&lt;`: {text}");
                seen.push_str(&text);
            }
            Event::InlineHtml(html) => panic!("reads as a tag: {html}"),
            Event::Html(html) => assert!(INTRO.contains(&*html), "reads as HTML: {html}"),
            _ => {}
        }
    }
    seen
}

#[test]
fn the_reference_shows_every_lt_as_written() {
    seen(&reference());
}

/// A `<name>` in prose would read as a tag, and an `&lt;` in a code span would
/// show as it is: both read as the registry wrote them.
#[test]
fn a_lt_reads_as_itself_in_prose_and_in_a_code_span() {
    let def = Def {
        help: "Picks a `[profiles.<name>]` table, or <name> alone",
        detail: Some("`--resume <id>` goes on; <id> is the session's"),
        ..DEFS[0]
    };
    let seen = seen(&help(&def));
    for written in [
        "[profiles.<name>]",
        "or <name> alone",
        "--resume <id>",
        "<id> is",
    ] {
        assert!(seen.contains(written), "{written:?} is not in {seen:?}");
    }
}
