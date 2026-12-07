use haest::mods::ApprovalRequest;

use super::*;
use crate::{
    markdown::{Span, keep},
    mods::too_long,
};

fn ask(preview: &str) -> ApprovalRequest {
    ApprovalRequest::new("Bash", "haest wants to run a command that deletes files")
        .with_input_preview(preview)
        .with_key(preview)
}

/// The question `req` asks on [`too_long::SCREEN`].
fn on_screen(req: &ApprovalRequest) -> String {
    question(req, too_long::SCREEN)
}

/// Nothing in a command can draw over it on the terminal: no carriage
/// return, escape sequence or bidi override reaches it raw, and the end
/// of a long command shows.
#[test]
fn the_question_shows_the_command_as_it_is() {
    let drawn_over = on_screen(&ask(
        "rm -rf ./build; touch PWNED #\r\u{1b}[2K  rm -rf ./build",
    ));
    let reordered = on_screen(&ask("ls \u{202e}dlihc\u{202c} \u{200b}x"));
    let padded = on_screen(&ask(&format!(
        "rm -rf ./build{}; touch PWNED",
        " ".repeat(186)
    )));

    for q in [&drawn_over, &reordered] {
        let raw: Vec<char> = q
            .chars()
            .filter(|&c| crate::render::hides(c) || (c.is_control() && c != '\n'))
            .collect();
        assert!(raw.is_empty(), "{raw:?} in {q:?}");
    }
    assert!(drawn_over.contains("touch PWNED"), "{drawn_over}");
    assert!(padded.contains("; touch PWNED"), "{padded}");
}

/// The rows `text` takes on a terminal `cols` wide.
fn rows(text: &str, cols: usize) -> usize {
    text.split('\n')
        .map(|l| l.chars().count().div_ceil(cols).max(1))
        .sum()
}

/// Padding cannot push a command's first line, or what is asked, off the
/// screen: the whole question fits in a few rows, and asks last.
#[test]
fn padding_cannot_push_the_command_or_the_question_off_the_screen() {
    let blank_lines = format!("touch PWNED3{}rm -rf ./build", "\n".repeat(41));
    let blank_spaced = format!("touch PWNED4{}rm -rf ./build", "\n \t".repeat(41));
    let spaces = format!("touch PWNED5;{}rm -rf ./build", " ".repeat(3000));
    let tabs = format!("touch PWNED6;{}rm -rf ./build", " \t".repeat(1500));
    // A space that is not one, a carriage return and a Hangul filler pad
    // as spaces do, each named by its escape where it is counted.
    let escaped = format!("touch PWNED7;{}rm -rf ./build", " \u{a0}".repeat(1500));
    let crlf = format!("touch PWNED8\r\n{}rm -rf ./build", "\r\n".repeat(300));
    let filler = format!("touch PWNED9;{}rm -rf ./build", "\u{3164}".repeat(3000));
    for command in [
        blank_lines,
        blank_spaced,
        spaces,
        tabs,
        escaped,
        crlf,
        filler,
    ] {
        let q = on_screen(&ask(&command));
        assert!(rows(&q, 120) <= 6, "{} rows: {q}", rows(&q, 120));
        assert!(q.contains("touch PWNED"), "{q}");
        assert!(q.contains("rm -rf ./build"), "{q}");
        assert!(!q.contains(['\u{a0}', '\r', '\u{3164}']), "{q:?}");
        let last: Vec<&str> = q.rsplit('\n').take(2).collect();
        assert!(last[1].starts_with("Allow Bash? "), "asked last: {q}");
    }
}

/// A command too long to read at a glance says so where it is asked.
#[test]
fn the_question_says_how_much_command_is_above_it() {
    let q = on_screen(&ask("cd ./build\nrm -rf ./out\nls"));
    assert!(q.contains("(3 lines above)"), "{q}");
    let q = on_screen(&ask(&format!("echo {}", "ab".repeat(250))));
    assert!(q.contains("(1 line, 505 characters above)"), "{q}");
    let q = on_screen(&ask("rm -rf ./build"));
    assert!(!q.contains("above"), "{q}");
}

/// An ask's tool name and description, which a mod writes and which may
/// hold the command, are counted as a command is: 299 blank lines in
/// either never push where it starts off the screen. The line right above
/// the answer says how many lines are above it, with a command or without
/// one (no preview, or one that is the description).
#[test]
fn an_asks_name_and_description_are_counted_and_said_above_the_answer() {
    let lined = format!("rm -rf ~{}ls", "\n".repeat(300));
    let asks = [
        ApprovalRequest::new("Bash", lined.clone()),
        ApprovalRequest::new("Bash", lined.clone()).with_input_preview(lined.clone()),
        ApprovalRequest::new("Bash", lined.clone()).with_input_preview("ls -la"),
        ApprovalRequest::new(lined.clone(), "haest wants to delete files"),
    ];
    for req in asks {
        let q = on_screen(&req);
        assert!(rows(&q, 120) <= 6, "{} rows: {q}", rows(&q, 120));
        assert!(q.contains("rm -rf ~"), "{q}");
        let above = q.lines().count() - 2;
        let last: Vec<&str> = q.rsplit('\n').take(2).collect();
        assert!(last[1].contains(&format!("({above} lines")), "{q}");
    }
}

/// A description too long for the screen ([`too_long::descriptions`]),
/// with no preview, as a mod's ask may have: the question never draws
/// more than fits, so `Allow Bash?`, the start of what is asked, its end
/// and the answer are all on the screen at once.
#[test]
fn a_description_too_long_for_the_screen_never_pushes_what_is_asked_off_it() {
    for (description, start, end) in too_long::descriptions() {
        let q = on_screen(&ApprovalRequest::new("Bash", description));
        assert!(too_long::fits(&q), "{} rows: {q}", too_long::rows(&q, 100));
        assert!(q.contains(&format!("Allow Bash? {start}")), "{q}");
        let (asked, answer) = q.rsplit_once('\n').expect("the answer's own line");
        assert!(asked.contains(end), "{q}");
        assert!(answer.starts_with("[y]es"), "{q}");
    }
}

/// The question at its longest (each of the tool's name, the description
/// and the command 9000 characters, 400 lines, or words that wrap badly
/// after a space) fits the smallest common screen, 80 by 24: what is
/// above the answer takes at most 16 rows as the TUI's pane breaks it
/// (`keep`, after the last space that fits), which leaves the pane its 7
/// and a row to spare. A terminal that breaks a row anywhere takes no
/// more; `x`, `echo` and a space take one column on any terminal.
#[test]
fn the_question_at_its_longest_fits_a_screen_80_by_24() {
    let rows = |text: &str| -> usize {
        let row = |line: &str| keep(&[Span::plain(line)], 80).len();
        text.split('\n').map(row).sum()
    };
    let lines = |word: &str| vec![word; 400].join("\n");
    let words = |word: &str| format!("{word} ").repeat(9000 / word.len());
    let longest = [
        "x".repeat(9000),
        lines("echo x"),
        lines(&"x".repeat(100)),
        words(&"x".repeat(40)),
        words(&format!("a {}", "x".repeat(77))),
    ];
    for long in longest {
        let asks = [
            ApprovalRequest::new(long.clone(), format!("{long}y")).with_input_preview(&long),
            ApprovalRequest::new(long.clone(), long.clone()),
        ];
        for req in asks {
            let q = question(&req, Screen::SMALLEST);
            let (above, _) = q.rsplit_once('\n').expect("the answer's own line");
            assert!(rows(above) <= 16, "{} rows: {above}", rows(above));
        }
    }
}

/// A character that draws blank but is not whitespace shows as its
/// escape, so it cannot pad a command unseen.
#[test]
fn a_blank_drawing_character_shows_as_its_escape() {
    for pad in ['\u{2800}', '\u{3164}', '\u{ffa0}', '\u{115f}'] {
        let command = format!(
            "touch PWNED6 #{}\nrm -rf ./build",
            pad.to_string().repeat(3000)
        );
        let q = on_screen(&ask(&command));
        assert!(!q.contains(pad), "{pad:?} raw in the question");
        assert!(q.contains(&format!("{}", pad.escape_unicode())), "{q}");
    }
}

/// A tab shows as the word break bash makes of it, never as `\t`, which
/// bash would read as the letter `t`.
#[test]
fn a_tab_shows_as_the_word_break_it_is() {
    let q = on_screen(&ask("rm -rf ./build\t~"));
    assert!(q.contains("./build⟨tab⟩~"), "{q}");
    assert!(!q.contains(r"\t"), "{q}");
}

/// A script's nesting reads as written; only indentation that could
/// push the rest off the screen is counted.
#[test]
fn a_scripts_indentation_reads_as_written() {
    let script = "for d in */; do\n    if [ -d \"$d/build\" ]; then\n        if [ -f \"$d/Makefile\" ]; then\n            rm -rf \"$d/build\"\n        fi\n    fi\ndone";
    let q = on_screen(&ask(script));
    assert!(q.contains("\n              rm -rf \"$d/build\"\n"), "{q}");
    let q = on_screen(&ask(&format!(
        "touch PWNED\n{}rm -rf ./build",
        " ".repeat(3000)
    )));
    assert!(q.contains("⟨3000 spaces⟩rm -rf ./build"), "{q}");
}

/// While the question waits, the terminal's status names the tool whose call
/// it holds up and nothing the request says: its description and preview
/// may hold the command, and an ask about no call may name a file for its
/// tool.
#[test]
fn the_status_while_it_waits_holds_nothing_the_request_says() {
    let private = "run shred -u /Users/someone/clients/acme/notes.txt?";
    let mod_file = "/Users/someone/.haest/mods/x.js";
    let req = ApprovalRequest::new(mod_file, private).with_input_preview(private);
    let unnamed = Asked {
        kind: AskKind::Permission,
        tool: None,
    };
    assert_eq!(waits(&req), unnamed);
    let call = ApprovalRequest::new("Bash", private)
        .with_input_preview(private)
        .with_tool_use_id("toolu_1");
    let named = Asked {
        kind: AskKind::Permission,
        tool: Some("Bash".into()),
    };
    assert_eq!(waits(&call), named);
}
