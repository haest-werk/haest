//! What the stream promises: however the answer arrives, it draws what it
//! draws whole, and nothing that may still change shows early.

use super::{TABLE, WIDTHS, doc, in_pieces, whole};
use crate::markdown::{Feed, Line};

/// A fence's body holds a line that reads as a closing fence once
/// trimmed (indented four spaces, so it is not one), then a heading.
const NOT_CLOSED: &str = "```markdown\n1. Step\n    ```\n# not a heading\n```\n\nAfter.\n";

/// A link by reference, its definition in a block of its own after it.
const BY_REFERENCE: &str = "See [the docs][d].\n\n[d]: https://example.com/docs\n";

/// Lists numbered from 7 past 9 (their markers widen), an item with a
/// nested list, one with two paragraphs, a number the list ignores, then a
/// bulleted list with a task.
const LISTS: &str = "7. one\n8. two\n   - nested\n   - nested two\n9. three\n\n   a second paragraph\n10. four\n1. five\n- a new list\n- [ ] task\n";

/// A fence whose language wraps its first line at 40 columns.
const LONG_FENCE: &str = "```a-language-name-long-enough-to-wrap-at-forty-columns\nfn main() {}\n\tlet x = 1;\n```\nAfter.\n";

/// Python whose string runs over three lines: its middle line is coloured
/// as the string it is in, not as the code it reads as alone.
const STRING_OVER_LINES: &str = "```python\ndef f():\n    \"\"\"Says\n    def not_code(): pass\n    \"\"\"\n    return 1\n```\nAfter.\n";

/// A fence the answer cut off inside a string over lines, after a
/// paragraph.
const CUT_FENCE: &str = "Intro.\n\n```python\ndef f():\n    \"\"\"Says\n    def not_code(): pass\n";

/// A fence with no lines, between two paragraphs.
const EMPTY_FENCE: &str = "Intro.\n\n```rust\n```\n\nAfter.\n";

/// However the answer arrives, a character at a time or in pieces, it
/// draws what it draws whole.
#[test]
fn an_answer_streamed_in_pieces_draws_what_it_draws_whole() {
    let inputs = [
        TABLE,
        NOT_CLOSED,
        BY_REFERENCE,
        LISTS,
        LONG_FENCE,
        STRING_OVER_LINES,
        CUT_FENCE,
        EMPTY_FENCE,
    ]
    .map(String::from);
    for md in inputs.into_iter().chain([doc()]) {
        for width in WIDTHS {
            let whole = whole(&md, width);
            for size in [1, 7, 64] {
                assert_eq!(
                    in_pieces(&md, size, width),
                    whole,
                    "{size} at a time, at {width}"
                );
            }
        }
    }
}

/// A definition no link in its block uses is still drawn: its URL is not
/// lost, streamed or whole.
#[test]
fn a_links_definition_is_never_lost() {
    for width in WIDTHS {
        for lines in [
            whole(BY_REFERENCE, width),
            in_pieces(BY_REFERENCE, 1, width),
        ] {
            let text: Vec<String> = lines.iter().map(Line::text).collect();
            assert!(
                text.iter().any(|l| l.contains("https://example.com/docs")),
                "at {width}: {text:#?}"
            );
        }
    }
}

/// A table streamed a character at a time draws only once it is whole:
/// nothing of it shows before the line after its last row.
#[test]
fn a_table_is_drawn_only_once_it_is_whole() {
    let mut feed = Feed::default();
    let mut early = Vec::new();
    for c in TABLE.chars() {
        early.extend(feed.push(&c.to_string(), 80));
    }
    assert!(early.is_empty(), "{early:#?}");
    let next = feed.push("\n", 80);
    assert_eq!(next, whole(TABLE, 80));
}

/// A fence that streams lets out each line of its code as it comes, and
/// nothing else: no row before its first line but the blank one after the
/// paragraph, none between its lines, none under the line still being
/// written. Only once the answer ends with it still open does a row say it
/// was cut off.
#[test]
fn a_streaming_fence_shows_only_its_code_until_the_answer_cuts_it() {
    let text = |rows: &[Line]| rows.iter().map(Line::text).collect::<Vec<_>>();
    let mut feed = Feed::default();
    let first = feed.push("Intro.\n\n```python\nx = 1\n", 80);
    assert_eq!(text(&first), ["Intro.", "", "x = 1"]);
    assert_eq!(text(&feed.push("y = 2\n", 80)), ["y = 2"]);
    feed.push("z", 80);
    assert_eq!(text(&feed.held(80)), ["z"]);
    let end = feed.finish(80);
    assert_eq!(end.len(), 2, "{end:#?}");
    assert_eq!(end[0].text(), "z");
}

/// What is held is drawn as it stands: once more is fed, or at another
/// width, it is drawn again, never kept from before (it is kept only
/// while neither changed).
#[test]
fn what_is_held_follows_what_was_fed_and_the_width() {
    let mut feed = Feed::default();
    let text = |rows: &[Line]| rows.iter().map(Line::text).collect::<Vec<_>>().join("|");
    feed.push("A paragraph that is still being", 80);
    assert_eq!(text(&feed.held(80)), "A paragraph that is still being");
    assert_eq!(text(&feed.held(80)), "A paragraph that is still being");
    feed.push(" written", 80);
    assert_eq!(
        text(&feed.held(80)),
        "A paragraph that is still being written"
    );
    assert_eq!(
        text(&feed.held(20)),
        "A paragraph that is|still being written"
    );
    feed.push("\n\nNext.", 80);
    assert_eq!(text(&feed.held(20)), "|Next.");
    feed.finish(80);
    assert!(feed.held(80).is_empty());
}
