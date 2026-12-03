//! What the drawing promises, at 40, 80 and 120 columns: never how it
//! looks.

use super::{Line, Stream, ansi};
use crate::render::hides;

const WIDTHS: [usize; 3] = [40, 80, 120];

/// A table that fits as a grid at every width: aligned columns, CJK and
/// emoji, a cell that wraps at 40 and at 80.
const GRID: &str = "\
| Sort | Big O | Notes |
|:-----|:-----:|------:|
| Quick | n log n | Fast in practice: it picks a pivot and splits the rest around it, in place 🚀 |
| 归并排序 | n log n | Stable, and it needs as much memory again as the input it sorts |
";

/// A table whose words do not all fit a grid at 40 columns.
const TABLE: &str = "\
| Algorithm | Average | Worst | Notes |
|:----------|:-------:|------:|-------|
| Quicksort | O(n log n) | O(n²) | Fast in practice: it picks a pivot and partitions around it, in place |
| Merge sort 归并排序 | O(n log n) | O(n log n) | Stable 🚀, needs O(n) extra memory |
| Heapsort | `O(n log n)` | O(n log n) | In place, **not** stable |
";

/// In each line of code in [`doc`] wider than some width.
const LONG: &str = "a_very_long_name_that_runs_past_the_edge_of_any_terminal_this_test_draws_at";

/// Every element the card lists, in one answer.
fn doc() -> String {
    format!(
        "# Sorting, compared\n\
         \n\
         Here is a *short* paragraph with **strong** text, ~~a mistake~~, `inline code` and a \
         [link to the docs](https://doc.rust-lang.org/std/primitive.slice.html#method.sort_unstable_by_key) \
         that is long enough to wrap at every width this test draws at, twice over at forty.\n\
         \n\
         ## A list\n\
         \n\
         1. First, a long item whose text wraps under its own number with a hanging indent at forty\n\
         2. Second\n   - nested bullet\n   - [x] done task\n   - [ ] open task with enough words to wrap\n\
         7. Seventh\n\
         \n\
         > A quote that goes on long enough to wrap behind its bar at forty columns.\n\
         >\n\
         > - a list in it\n\
         \n\
         {TABLE}\
         Prose right after the table, with no blank line.\n\
         \n\
         ```rust\n\
         fn main() {{\n    let {LONG} = vec![1, 2, 3];\n\tprintln!(\"{{{LONG}:?}}\");\n}}\n\
         ```\n\
         \n\
         ---\n\
         \n\
         ![a diagram](https://example.com/diagram.png) and a footnote[^1], 日本語の文章も折り返す必要がありますので、少し長めに書いておきます。\n\
         \n\
         <div>raw html</div>\n\
         \n\
         [^1]: The footnote's text.\n"
    )
}

fn whole(md: &str, width: usize) -> Vec<Line> {
    let mut stream = Stream::default();
    let mut lines = stream.push(md, width);
    lines.extend(stream.finish(width));
    lines
}

/// `md` handed over `size` characters at a time.
fn in_pieces(md: &str, size: usize, width: usize) -> Vec<Line> {
    let chars: Vec<char> = md.chars().collect();
    let mut stream = Stream::default();
    let mut lines = Vec::new();
    for piece in chars.chunks(size) {
        lines.extend(stream.push(&piece.iter().collect::<String>(), width));
    }
    lines.extend(stream.finish(width));
    lines
}

#[test]
fn every_line_of_a_drawn_table_is_as_wide_as_the_next() {
    for width in WIDTHS {
        let lines = whole(GRID, width);
        let widths: Vec<usize> = lines.iter().map(Line::width).collect();
        assert!(lines.len() > 5, "at {width}: {lines:#?}");
        assert!(
            widths.iter().all(|&w| w == widths[0] && w <= width),
            "at {width}: {widths:?}"
        );
    }
}

/// A table wider than the terminal wraps its cells at their spaces and
/// never cuts a word or drops one: each is drawn whole on some line, in
/// the grid or, when its words do not all fit one, in `header: value`
/// lines.
#[test]
fn a_table_too_wide_for_the_terminal_loses_no_word() {
    let head: String = (0..14).map(|i| format!("| column {i} ")).collect();
    let row: String = (0..14).map(|i| format!("| value{i} ")).collect();
    let many = format!("{head}|\n{}|\n{row}|\n", "|---".repeat(14));
    for md in [GRID, TABLE, &many] {
        let words: Vec<&str> = md
            .lines()
            .filter(|l| !l.contains("---"))
            .flat_map(|l| l.split(['|', ' ', '`', '*']))
            .filter(|w| !w.is_empty() && w.is_ascii())
            .collect();
        for width in WIDTHS {
            let lines: Vec<String> = whole(md, width).iter().map(Line::text).collect();
            for word in &words {
                assert!(
                    lines.iter().any(|l| l.contains(word)),
                    "{word:?} at {width}:\n{}",
                    lines.join("\n")
                );
            }
        }
    }
}

#[test]
fn no_line_is_wider_than_the_width_but_a_line_of_code() {
    let doc = doc();
    for width in WIDTHS {
        for line in whole(&doc, width) {
            let text = line.text();
            assert!(
                line.width() <= width || text.contains(LONG),
                "{} columns at {width}: {text:?}",
                line.width()
            );
        }
    }
}

/// A fence's body holds a line that reads as a closing fence once
/// trimmed (indented four spaces, so it is not one), then a heading.
const NOT_CLOSED: &str = "```markdown\n1. Step\n    ```\n# not a heading\n```\n\nAfter.\n";

/// A link by reference, its definition in a block of its own after it.
const BY_REFERENCE: &str = "See [the docs][d].\n\n[d]: https://example.com/docs\n";

/// However the answer arrives, a character at a time or in pieces, it
/// draws what it draws whole.
#[test]
fn an_answer_streamed_in_pieces_draws_what_it_draws_whole() {
    let inputs = [TABLE, NOT_CLOSED, BY_REFERENCE].map(String::from);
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

/// A hard line break ends its row and nothing else: no drawn line holds a
/// line break, two lines that fit stay two rows, and in a quote each row
/// starts with the quote's bar.
#[test]
fn a_hard_break_ends_a_row_and_only_that() {
    let half = ["alpha"; 10].join(" ");
    let two = format!("{half}  \n{half}\n");
    for width in WIDTHS {
        for md in [
            "line one  \nline two\n",
            "line one\\\nline two\n",
            "> a  \n> b\n",
            &two,
        ] {
            let lines = whole(md, width);
            let text: Vec<String> = lines.iter().map(Line::text).collect();
            assert!(text.iter().all(|l| !l.contains('\n')), "{text:#?}");
            assert!(
                lines.iter().all(|l| l.width() <= width),
                "at {width}: {text:#?}"
            );
            if md.starts_with('>') {
                assert!(text.iter().all(|l| l.starts_with('│')), "{text:#?}");
            }
        }
        if width >= 80 {
            assert_eq!(whole(&two, width).len(), 2, "at {width}");
        }
    }
}

/// A fence draws closed once its closing fence comes, in a quote and in a
/// list item as at the top: more lines than it drew open, starting with
/// those.
#[test]
fn a_fence_closes_wherever_it_is() {
    for (open, close) in [
        ("```\ncode\n", "```\n"),
        ("> ```\n> code\n", "> ```\n"),
        ("- ```\n  code\n", "  ```\n"),
    ] {
        let opened = whole(open, 80);
        let closed = whole(&format!("{open}{close}"), 80);
        assert!(
            closed.len() > opened.len() && closed.starts_with(&opened),
            "{open:?}: {opened:#?} then {closed:#?}"
        );
    }
}

/// A table streamed a character at a time draws only once it is whole:
/// nothing of it shows before the line after its last row.
#[test]
fn a_table_is_drawn_only_once_it_is_whole() {
    let mut stream = Stream::default();
    let mut early = Vec::new();
    for c in TABLE.chars() {
        early.extend(stream.push(&c.to_string(), 80));
    }
    assert!(early.is_empty(), "{early:#?}");
    let next = stream.push("\n", 80);
    assert_eq!(next, whole(TABLE, 80));
}

/// Nothing the model wrote reaches the terminal raw: an escape in a cell,
/// in a link's URL or in a code block, raw or as an HTML entity, comes out
/// as its escape. A URL that is not plain printable http(s) is never put in
/// an OSC 8 link, so it cannot end the sequence early.
#[test]
fn nothing_the_model_wrote_acts_on_the_terminal() {
    let md = "# Head \x1b[1m\n\n\
        | a \x1b[2J | b &#x1b;[31m |\n|---|---|\n| \x1b]8;;http://evil\x07x | \u{202e}abc &#7; |\n\n\
        [one](<https://ok.example/\x1b[2J>), [two](https://b&#x1b;c) and [three](https://fine.example/p)\n\n\
        ```sh\necho \x1b[2J \x07 \r done\n```\n";
    let out: String = whole(md, 80).iter().map(|l| ansi(l, true) + "\n").collect();
    assert_eq!(foreign(&out), Vec::<String>::new(), "{out}");
    assert!(out.contains(r"\u{1b}[2J"), "{out}");
    assert!(
        out.contains("\x1b]8;;https://fine.example/p\x1b\\"),
        "a plain URL links: {out}"
    );
    let plain: String = whole(md, 80).iter().map(|l| ansi(l, false)).collect();
    assert!(!plain.contains("\x1b]8"), "links off, no OSC 8: {plain}");
}

/// What in `out` is not text or one of haest's own escapes: SGR (`ESC [
/// digits m`) and OSC 8 around printable ASCII.
fn foreign(out: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = out;
    while let Some(c) = rest.chars().next() {
        if c == '\x1b' {
            let sgr = rest[1..].strip_prefix('[').and_then(|r| {
                let codes = r.find(|c: char| !c.is_ascii_digit() && c != ';')?;
                r[codes..].starts_with('m').then(|| 2 + codes + 1)
            });
            let osc = rest[1..].strip_prefix("]8;;").and_then(|r| {
                let url = r.find("\x1b\\")?;
                r[..url]
                    .bytes()
                    .all(|b| b.is_ascii_graphic())
                    .then(|| 5 + url + 2)
            });
            match sgr.or(osc) {
                Some(n) => rest = &rest[n..],
                None => {
                    found.push(rest.chars().take(12).collect());
                    rest = &rest[1..];
                }
            }
            continue;
        }
        if hides(c) || (c.is_control() && c != '\n') {
            found.push(c.escape_unicode().to_string());
        }
        rest = &rest[c.len_utf8()..];
    }
    found
}
