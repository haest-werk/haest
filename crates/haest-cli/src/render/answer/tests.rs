use std::time::Instant;

use haest::{LoopEvent, StopReason};

use super::opens_links;
use crate::render::{Level, Renderer, tests::turn_end};

fn text(text: &str) -> LoopEvent {
    LoopEvent::TextDelta { text: text.into() }
}

/// What `evs` put on stdout, drawn as markdown at 80 columns, and the
/// stdout it had after the first `seen` of them, both without their SGR
/// codes.
fn drawn(evs: &[LoopEvent], seen: usize) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut early = String::new();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false)
            .inert_answer()
            .markdown(|| 80, false);
        for (n, ev) in evs.iter().enumerate() {
            if n == seen {
                early = String::from_utf8(r.out.clone()).unwrap();
            }
            r.event(ev, Instant::now());
        }
    }
    (strip(&String::from_utf8(out).unwrap()), strip(&early))
}

/// What an answer of `md` puts on stdout, drawn as markdown at 80 columns
/// with its colours, or with `NO_COLOR` set (`no_color`).
fn coloured(md: &str, no_color: bool) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, true)
            .inert_answer()
            .markdown(|| 80, false)
            .with_no_color(no_color);
        r.event(&text(md), Instant::now());
        r.event(&turn_end(StopReason::EndTurn, None), Instant::now());
    }
    String::from_utf8(out).unwrap()
}

/// The SGR sequences in `out` that set a colour (30-49, 90-107).
fn colours(out: &str) -> Vec<String> {
    out.split('\x1b')
        .filter_map(|seq| seq.strip_prefix('[')?.split_once('m'))
        .map(|(codes, _)| codes)
        .filter(|codes| {
            codes.split(';').any(|c| {
                c.parse::<u8>()
                    .is_ok_and(|n| matches!(n, 30..=49 | 90..=107))
            })
        })
        .map(str::to_owned)
        .collect()
}

/// With `NO_COLOR` set the answer is the same text, a code block's too, and
/// no colour: only its modifiers (bold, dim) are written.
#[test]
fn with_no_color_the_answer_is_the_same_text_in_no_colour() {
    let md = "# Fixed\n\nSee `greet()`:\n\n```python\ndef greet(name):\n    return f\"Hello, {name}!\"  # fixed\n```\n";
    let (with, without) = (coloured(md, false), coloured(md, true));
    assert_eq!(strip(&without), strip(&with));
    assert!(!colours(&with).is_empty(), "{with:?}");
    assert_eq!(colours(&without), Vec::<String>::new(), "{without:?}");
}

/// A code block's rows are on its tint to a column short of the screen:
/// erased in it (`ECH`) after the text, never written as spaces, so a copy
/// of the block is its code. With `NO_COLOR` there is no tint.
#[test]
fn a_code_rows_tint_is_erased_after_its_text_and_gone_under_no_color() {
    let md = "Run:\n\n```sh\ncargo test\n```\n";
    let (with, without) = (coloured(md, false), coloured(md, true));
    let row = with.lines().find(|l| l.contains("cargo")).unwrap();
    // The margin's 2 columns and the 10 of the code: 67 to column 79.
    assert!(row.ends_with("\x1b[67X\x1b[0m"), "{row:?}");
    assert!(!strip(row).ends_with(' '), "{row:?}");
    assert!(!without.contains("X\x1b"), "{without:?}");
}

/// Code streams a line at a time once its fence opens; a fence the turn
/// cut off (interrupted, failed, out of tokens) still shows to its last
/// line.
#[test]
fn a_fence_the_turn_cut_off_is_still_drawn() {
    let evs = [
        text("Here:\n\n```rust\nfn main() {\n    let x"),
        text(" = 1;"),
        turn_end(StopReason::Aborted, None),
    ];
    let (out, early) = drawn(&evs, 2);
    assert!(
        early.contains("fn main() {"),
        "a whole line streams: {early:?}"
    );
    assert!(!early.contains("let x"), "half a line waits: {early:?}");
    assert!(out.contains("let x = 1;"), "{out:?}");
}

/// A line for the human while a table streams (a notice, a subagent's
/// line) goes to stderr and leaves the table whole: it is drawn once, every
/// line as wide as the next.
#[test]
fn a_notice_while_a_table_streams_leaves_it_whole() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false)
            .inert_answer()
            .markdown(|| 80, false);
        r.event(&text("| a | b |\n|---|---|\n| 1 |"), Instant::now());
        r.notice(Level::Info, "job b1 exited");
        r.event(&text(" 2 |\n| 3 | 4 |\n"), Instant::now());
        r.event(&turn_end(StopReason::EndTurn, None), Instant::now());
    }
    let out = String::from_utf8(out).unwrap();
    let widths: Vec<usize> = out.lines().map(|l| strip(l).chars().count()).collect();
    assert!(widths.len() >= 5, "{out}");
    assert!(widths.iter().all(|&w| w == widths[0]), "{out}");
    assert!(String::from_utf8(err).unwrap().contains("job b1 exited"));
}

/// What `evs` put above an open prompt, drawn as markdown at 80 columns,
/// without its SGR codes; stdout and stderr stay empty.
fn above(evs: &[LoopEvent]) -> Vec<String> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false)
            .inert_answer()
            .markdown(|| 80, false);
        r.prompt_opens(Some(tx.into()));
        evs.iter().for_each(|ev| r.event(ev, Instant::now()));
    }
    assert!(out.is_empty() && err.is_empty());
    rx.try_iter().map(|l| strip(&l)).collect()
}

/// `haest attach` keeps the prompt open while turns run: drawn lines go
/// above it, whole, never onto stdout under what is being typed.
#[test]
fn while_the_prompt_is_open_drawn_lines_go_above_it() {
    let above = above(&[
        text("# Title\n\n- one\n- two"),
        turn_end(StopReason::EndTurn, None),
    ]);
    assert!(
        above
            .iter()
            .any(|l| l.contains("Title") && !l.contains('#'))
    );
    assert!(above.iter().any(|l| l.contains("two")), "{above:?}");
}

/// A thought or a tool call ends the text block before it: what the
/// drawing holds of it is drawn then (above the thought), and the text
/// after starts a block of its own.
#[test]
fn a_thought_or_a_call_draws_the_text_before_it() {
    let think = LoopEvent::ThinkingDelta {
        text: "pondering\n".into(),
    };
    let call = LoopEvent::ToolCallStart {
        id: "a".into(),
        name: "Bash".into(),
    };
    for between in [think, call] {
        let above = above(&[
            text("Before."),
            between,
            text("After.\n"),
            turn_end(StopReason::EndTurn, None),
        ]);
        let at = |what: &str| above.iter().position(|l| l.contains(what));
        assert!(at("Before.").is_some(), "{above:?}");
        assert!(at("Before.") < at("After."), "one block each: {above:?}");
        let thought = at("pondering");
        assert!(thought.is_none_or(|t| at("Before.") < Some(t)), "{above:?}");
    }
}

#[test]
fn links_open_only_where_the_terminal_is_known_to_open_them() {
    let at = |vars: &[(&str, &str)]| {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        opens_links(move |name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
    };
    assert!(at(&[("TERM_PROGRAM", "iTerm.app")]));
    assert!(at(&[("VTE_VERSION", "7600")]));
    assert!(!at(&[("VTE_VERSION", "4600")]));
    assert!(!at(&[("TERM_PROGRAM", "tmux"), ("KITTY_WINDOW_ID", "1")]));
    assert!(!at(&[("TERM", "xterm-256color")]));
    // screen drops OSC 8, and prints a URL past its buffer as text; its
    // `term` set in .screenrc, `TERM` does not say screen.
    let screen = [
        ("STY", "4578.ttys025.host"),
        ("TERM", "xterm-256color"),
        ("TERM_PROGRAM", "ghostty"),
    ];
    assert!(!at(&screen), "under GNU screen");
    assert!(!at(&[
        ("TERM_PROGRAM", "iTerm.app"),
        ("FORCE_HYPERLINK", "0")
    ]));
    assert!(at(&[("TERM", "dumb"), ("FORCE_HYPERLINK", "1")]));
}

/// `line` without haest's SGR codes.
fn strip(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('\x1b') {
        out.push_str(&rest[..at]);
        let end = rest[at..].find('m').map_or(rest.len(), |m| at + m + 1);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
