//! What the seam promises: the text as it came (inert, tabs to their
//! stops), coloured by its language, each line from where the lines before
//! it left off. Never which colour: that is the theme's.

use super::{Highlighter, LONGEST};
use crate::{
    markdown::{Span, Style, tabs},
    render::inert,
};

/// Every language the card names, by the words a fence or a file names it
/// with, each with a line holding a keyword, a string or a name.
const LANGUAGES: &[(&str, &str)] = &[
    ("rust", "fn main() { let s = \"hi\"; }"),
    ("rs", "pub struct Point { x: u32 }"),
    ("ts", "const n: number = 1;"),
    (
        "typescript",
        "export function f(): string { return \"a\"; }",
    ),
    ("tsx", "const a = <div className=\"x\">hi</div>;"),
    ("js", "const s = \"hi\";"),
    ("javascript", "function f() { return 1; }"),
    ("python", "def greet(name): return \"hi\""),
    ("py", "import os"),
    ("bash", "echo \"hi\" && exit 1"),
    ("sh", "if [ -f x ]; then echo yes; fi"),
    ("json", "{\"a\": 1, \"b\": true}"),
    ("toml", "name = \"haest\""),
    ("yaml", "name: \"haest\""),
    ("yml", "- 1"),
    ("go", "func main() { s := \"hi\" }"),
    ("diff", "+added line"),
    ("html", "<div class=\"a\">hi</div>"),
    ("css", "a { color: red; }"),
    ("sql", "SELECT name FROM users WHERE id = 1;"),
    ("md", "# A heading"),
    ("markdown", "Some **bold** text"),
    ("shell", "echo \"hi\" | wc -l"),
    ("console", "$ cargo build --release"),
    ("jsx", "const a = <b>{\"hi\"}</b>;"),
    ("jsonc", "{\"a\": 1} // why"),
    ("golang", "package main"),
    ("Python", "def f(): pass"),
    ("TSX", "let x = 1;"),
];

fn text(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// The style `word` is drawn in on a line drawn as `spans`: its first
/// character's.
fn style_of(spans: &[Span], word: &str) -> Style {
    let at = text(spans).find(word).expect(word);
    let mut start = 0;
    for span in spans {
        if at < start + span.text.len() {
            return span.style;
        }
        start += span.text.len();
    }
    unreachable!("{word} is in the text")
}

/// The text as a block drawn plain shows it.
fn plain(line: &str) -> String {
    tabs(&inert(line), 0)
}

#[test]
fn every_language_named_is_coloured_and_keeps_its_text() {
    for (language, line) in LANGUAGES {
        let spans = Highlighter::new(language).line(line);
        assert_eq!(text(&spans), plain(line), "{language}");
        assert!(
            spans.iter().any(|s| s.style.fg.is_some()),
            "{language}: {spans:#?}"
        );
    }
}

#[test]
fn a_keyword_and_a_string_are_told_apart() {
    let spans = Highlighter::new("python").line("def f(): return \"s\"");
    let (keyword, string) = (style_of(&spans, "def"), style_of(&spans, "\"s\""));
    assert!(keyword.fg.is_some() && string.fg.is_some(), "{spans:#?}");
    assert_ne!(keyword, string, "{spans:#?}");
}

/// No language, or one haest does not know: the text, unstyled, as a
/// block drawn plain shows it.
#[test]
fn an_unknown_or_empty_language_is_plain() {
    let line = "\tif x:\t# \x1b[2J";
    for language in ["", "no-such-language"] {
        let spans = Highlighter::new(language).line(line);
        assert_eq!(text(&spans), plain(line), "{language:?}");
        assert!(
            spans.iter().all(|s| s.style == Style::default()),
            "{language:?}: {spans:#?}"
        );
    }
}

/// A string over three lines: its middle line is the string's, though on
/// its own it reads as code.
#[test]
fn a_line_goes_on_from_the_lines_before_it() {
    let middle = "def not_code(): pass";
    let mut h = Highlighter::new("python");
    let first = h.line("s = \"\"\"");
    let inside = h.line(middle);
    let alone = Highlighter::new("python").line(middle);
    assert_eq!(
        style_of(&inside, "def"),
        style_of(&first, "\"\"\""),
        "{inside:#?}"
    );
    assert_ne!(style_of(&inside, "def"), style_of(&alone, "def"));
}

/// Nothing in the code acts on the terminal, and a tab reaches its stop
/// counted from the line's start, across the spans the colours cut it in.
#[test]
fn the_text_is_inert_and_its_tabs_reach_their_stops() {
    let line = "\tx = \"\x1b[2J\u{202e}\"\t# \x07done\r";
    let spans = Highlighter::new("python").line(line);
    assert_eq!(text(&spans), plain(line));
    assert!(spans.len() > 1, "{spans:#?}");
    let raw: Vec<char> = text(&spans).chars().filter(|c| c.is_control()).collect();
    assert!(raw.is_empty(), "{raw:?}");
}

/// A line too long to colour in time is drawn plain, and the rest of its
/// block too: what it left open is not known.
#[test]
fn a_line_too_long_is_plain_and_so_is_the_rest_of_its_block() {
    let mut h = Highlighter::new("python");
    let long = format!("x = \"{}\"", "a".repeat(LONGEST));
    for line in [long.as_str(), "def f(): pass"] {
        let spans = h.line(line);
        assert_eq!(text(&spans), plain(line));
        assert!(spans.iter().all(|s| s.style == Style::default()));
    }
}
