//! What a drawn ANVIL fence promises, at 40, 80 and 120 columns: never how
//! it looks.

use anvil_md::{Fence, Kind, parse};

use super::{draw, names_an_unknown_kind};
use crate::markdown::{
    Feed, Line, ansi,
    tests::{foreign, in_pieces, whole},
};

const WIDTHS: [usize; 3] = [40, 80, 120];

/// A block of each kind that asks, and a note.
const FENCE: &str = "\
@choice id=kind recommend=product
? What are we actually building?
: If it is more than one, pick the one that pays for the others.
- site    | Marketing site     | pages, no login
- product | Product UI         | accounts, state, real users
- !scrap  | Start from scratch | we bin the existing brand

@input id=company
? Tell me who you are
_ legal*  | text   | Legal name | Acme Ltd
_ seats   | number | Seats      |          | min=1 | max=40

@scale id=tone steps=5
? Set the dials
% formal | Formal | Playful | 2

@note tone=warn
? Heads up
The **old** brand goes.
";

fn text(lines: &[Line]) -> Vec<String> {
    lines.iter().map(Line::text).collect()
}

/// Every row, field and dial the agent wrote is drawn, with the row
/// `recommend=` names marked once and the `!` row marked destructive.
#[test]
fn every_row_is_drawn_and_the_recommended_and_destructive_ones_marked() {
    for width in WIDTHS {
        let lines = text(&draw(FENCE, width, true));
        let all = lines.join("\n");
        for word in [
            "Marketing site",
            "Product UI",
            "Start from scratch",
            "Legal name",
            "Seats",
            "Formal",
            "Playful",
            "Heads up",
        ] {
            assert!(all.contains(word), "{word:?} at {width}:\n{all}");
        }
        assert_eq!(all.matches("recommended").count(), 1, "at {width}:\n{all}");
        assert_eq!(all.matches("destructive").count(), 1, "at {width}:\n{all}");
        if width >= 80 {
            let row = |label| lines.iter().find(|l| l.contains(label)).unwrap();
            assert!(row("Product UI").contains("recommended"), "{all}");
            assert!(row("Start from scratch").contains("destructive"), "{all}");
        }
    }
}

#[test]
fn no_line_is_wider_than_the_width() {
    for width in WIDTHS {
        for line in draw(FENCE, width, true) {
            assert!(line.width() <= width, "at {width}: {:?}", line.text());
        }
    }
}

/// A head the agent fills (a message's `channel=` and `state=`) wraps to
/// the width like every other line, and so does the foot of a fence the
/// answer cut off; nothing of either is lost.
#[test]
fn a_long_head_and_a_cut_off_foot_stay_within_the_width() {
    let long = "x".repeat(70);
    let fence = format!("@message id=m channel={long} state={long}\nHello.");
    for width in WIDTHS {
        for closed in [true, false] {
            let lines = draw(&fence, width, closed);
            for line in &lines {
                assert!(line.width() <= width, "at {width}: {:?}", line.text());
            }
            let all = text(&lines).concat();
            assert_eq!(all.matches('x').count(), 140, "at {width}:\n{all}");
            if !closed {
                for word in ["cut", "off", "answer", "ended", "before", "closed"] {
                    assert!(all.contains(word), "{word:?} at {width}:\n{all}");
                }
            }
        }
    }
}

/// An escape the agent wrote in a prompt, a row, a hint, a note, or in a
/// kind nobody knows, comes out as its escape: nothing it wrote acts on
/// the terminal.
#[test]
fn nothing_the_agent_wrote_acts_on_the_terminal() {
    let fences = [
        "@choice id=a\n? Pick \x1b[2J one\n- x | X \x1b]8;;http://evil\x07 | hint \x1b[31m\n- y | Y",
        "@note\n? Note \x1b[2J\nBody \x1b[2J and \u{202e}abc\n",
        "@poll id=p\n? Lunch \x1b[2J?\n- a | A \x1b[2J",
    ];
    for fence in fences {
        let out: String = draw(fence, 80, true)
            .iter()
            .map(|l| ansi(l, true) + "\n")
            .collect();
        assert_eq!(foreign(&out), Vec::<String>::new(), "{out}");
        assert!(out.contains(r"\u{1b}[2J"), "{out}");
    }
}

/// A kind the parser does not know is shown as the agent wrote it, with
/// every warning its parse gave: never guessed at.
#[test]
fn a_kind_nobody_knows_is_shown_as_written_with_its_warnings() {
    let fence = "@poll id=lunch\n? Where for lunch?\n- thai | Thai\n- pizza | Pizza";
    let warnings: Vec<String> = parse(fence, Fence::Complete)
        .walk()
        .flat_map(|b| b.warnings.clone())
        .collect();
    assert!(!warnings.is_empty(), "the parser says nothing of @poll");
    let all = text(&draw(fence, 80, true)).join("\n");
    for line in fence.lines() {
        assert!(all.contains(line), "{line:?} not shown:\n{all}");
    }
    for warning in &warnings {
        assert!(
            all.contains(warning.as_str()),
            "{warning:?} not shown:\n{all}"
        );
    }
}

/// A header names an unknown kind exactly when the parser reads it as one,
/// a note holding the line; `@end` closes a container and names nothing.
#[test]
fn a_kind_is_unknown_when_the_parser_does_not_know_it() {
    let headers = [
        ("@choice id=a", false),
        ("@Choice id=a", false),
        ("  @note tone=warn", false),
        ("@grid", false),
        ("@choice-x", false),
        ("@stack\n@end", false),
        ("@grid\n@END", false),
        ("@poll id=p", true),
        ("@notes", true),
        ("@", true),
        ("@ choice", true),
        ("@\u{e9}", true),
    ];
    for (body, unknown) in headers {
        let parsed = parse(body, Fence::Complete);
        let parser = parsed
            .walk()
            .any(|b| b.kind == Kind::Note && !b.prose.is_empty());
        assert_eq!(parser, unknown, "{body:?}: the parser");
        assert_eq!(names_an_unknown_kind(body), unknown, "{body:?}");
    }
}

/// A fence the answer cut off says so on its frame; a closed one does not.
#[test]
fn a_fence_the_answer_cut_off_says_so() {
    let cut = "@choice id=env\n? Deploy where?\n- prod | Production";
    let open = text(&draw(cut, 80, false));
    let closed = text(&draw(cut, 80, true));
    assert!(open.last().unwrap().contains("cut off"), "{open:#?}");
    assert!(!closed.join("\n").contains("cut off"), "{closed:#?}");
}

/// While the answer streams, an ANVIL fence is not drawn until it closes
/// (a line it drew could not be taken back): the lines before it are, and
/// handed over in any pieces the answer draws as it does whole.
#[test]
fn a_streaming_fence_is_drawn_only_once_it_closes() {
    let before = "Two questions.\n\n";
    let fence = "```anvil\n@choice id=env\n? Deploy where?\n- prod | Production\n";
    let mut feed = Feed::default();
    let mut drawn = feed.push(before, 80);
    drawn.extend(feed.push(fence, 80));
    let shown = text(&drawn).join("\n");
    assert!(shown.contains("Two questions."), "{shown}");
    assert!(
        !shown.contains("Production"),
        "drawn before it closed:\n{shown}"
    );
    let closed = feed.push("```\n\nAfter.\n", 80);
    assert!(text(&closed).join("\n").contains("Production"));

    let answer = format!("{before}{fence}```\n\nAfter.\n");
    for size in [1, 3, 7] {
        assert_eq!(
            in_pieces(&answer, size, 80),
            whole(&answer, 80),
            "in pieces of {size}"
        );
    }
}
