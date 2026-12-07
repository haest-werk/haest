use haest::mods::ApprovalRequest;

use super::*;
use crate::mods::too_long;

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

/// An ask's tool name and description, which a mod writes and which may
/// hold the command, are counted as a command is: 299 blank lines in
/// either never push where it starts off the screen, with a command or
/// without one (no preview, or one that is the description).
#[test]
fn an_asks_name_and_description_are_counted_as_a_command_is() {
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
    }
}

/// A description too long for the screen ([`too_long::descriptions`]),
/// with no preview, as a mod's ask may have: the question draws it whole
/// first, then what fits, so `Allow Bash?`, the start of what is asked,
/// its end and the answer are on the screen at once, and the rest a
/// scroll away, in the numbered copy above, line for line.
#[test]
fn a_description_too_long_for_the_screen_never_pushes_what_is_asked_off_it() {
    for (description, start, end) in too_long::descriptions() {
        let q = on_screen(&ApprovalRequest::new("Bash", description.clone()));
        let (_, shown) = on_the_screen(&q, 100, 60 - 7);
        for seen in ["Allow Bash?", start, end] {
            assert!(shown.contains(seen), "{seen:?} not on the screen:\n{shown}");
        }
        let whole = haest::mods::approval_preview(&description);
        let copy = too_long::whole_copy(&q).into_iter().map(|(_, line)| line);
        let copy = copy.collect::<Vec<_>>().join("\n");
        assert!(
            copy == whole || shown.contains(&whole),
            "not drawn whole: {q}"
        );
    }
}

/// The question at its longest (each of the tool's name, the description
/// and the command 9000 characters, 400 lines, or words that wrap badly
/// after a space) fits the smallest common screen, 80 by 24: the 16 rows
/// above the answer, as the TUI's pane breaks them (`keep`, after the last
/// space that fits) and as a terminal that breaks a row anywhere does,
/// which leave the pane its 7 and a row to spare, hold `Allow`, and the
/// start and the end of each part.
#[test]
fn the_question_at_its_longest_fits_a_screen_80_by_24() {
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
        let (name, what, command) = (
            format!("N0{long}N9"),
            format!("D0{long}D9"),
            format!("C0{long}C9"),
        );
        let asks = [
            ApprovalRequest::new(&name, &what).with_input_preview(&command),
            ApprovalRequest::new(&name, &what),
        ];
        for req in asks {
            let beside = !req.input_preview.is_empty();
            let q = question(&req, Screen::SMALLEST);
            let (_, shown) = on_the_screen(&q, 80, 16);
            let mut ends = vec!["Allow", "N0", "N9", "D0", "D9"];
            ends.extend(beside.then_some(["C0", "C9"]).into_iter().flatten());
            for end in ends {
                assert!(shown.contains(end), "{end} not on the screen:\n{shown}");
            }
        }
    }
}

/// What fits keeps to the rows the screen gives the question, a heading's
/// too, which takes 2 on a screen narrower than it (`⟨the tool name, 1
/// line, cut⟩` below 30 columns): on a screen 24 rows tall, 16 rows, all
/// but the pane's 7 and a row to spare. With the tool's name, the
/// description and the command each 9000 characters, and with a name of
/// 2 lines, whole, under `⟨the whole tool name, 2 lines⟩`.
#[test]
fn what_fits_keeps_to_the_screens_rows_with_its_headings() {
    let long = |at: &str| format!("{at}0{}{at}9", "x".repeat(9000));
    let reqs = [
        ApprovalRequest::new(long("N"), long("D")).with_input_preview(long("C")),
        ApprovalRequest::new(long("N"), long("D")),
        ApprovalRequest::new("/w/x\ny.js", long("D")).with_input_preview(long("C")),
    ];
    for cols in [80, 40, 29, 25, 20] {
        let on = Screen::new(cols, 24);
        for req in &reqs {
            let fit = Parts::fit(req, on, &Parts::whole(req, on));
            let drawn = drawn(&fit);
            let rows = too_long::rows(&drawn, cols);
            assert!(rows <= 16, "{rows} rows on {cols} columns:\n{drawn}");
        }
    }
}

/// What is above the answer, and what of it the last `rows` rows of a
/// screen `cols` wide show once it is drawn.
fn on_the_screen(q: &str, cols: usize, rows: usize) -> (&str, &str) {
    let (above, _) = q.rsplit_once('\n').expect("the answer's own line");
    (above, too_long::last_rows(above, cols, rows))
}

/// A 40-line script whose 21st line is `rm -rf ~/.ssh`.
fn script() -> String {
    let mut lines: Vec<String> = (0..40).map(|n| format!("echo step {n}")).collect();
    lines[20] = "rm -rf ~/.ssh".into();
    lines.join("\n")
}

/// The human approves what runs, all of it: a command too long for the
/// screen is drawn whole first, where the terminal's scrollback keeps it,
/// then cut to fit, so its start, its end and what is asked are on the
/// screen and its middle is a scroll away. A 40-line script's 21st line
/// is in the question, and the 16 rows above the answer on 80 by 24 show
/// `Allow Bash?`, its first line and its last.
#[test]
fn a_command_too_long_for_the_screen_shows_whole_above_what_fits() {
    let q = question(&ask(&script()), Screen::SMALLEST);
    let (_, shown) = on_the_screen(&q, 80, 16);
    let whole = too_long::whole_copy(&q);
    assert_eq!(
        whole.get(20),
        Some(&(21, "rm -rf ~/.ssh".to_owned())),
        "{q}"
    );
    for seen in ["Allow Bash?", "echo step 0\n", "echo step 39\n"] {
        assert!(shown.contains(seen), "{seen:?} not on the screen:\n{shown}");
    }
}

/// A command cannot fake a question in the copy drawn whole above what
/// fits, where the scrollback keeps it: haest wraps each of its lines
/// itself, after a numbered gutter, so none of it starts a row, where
/// only haest's own words go. The lines of [`too_long::faking`], which a
/// terminal 80 wide would wrap to start a row as a real question does,
/// and as its answer does, wherever they start, start none: one row asks,
/// and one is the answer's.
#[test]
fn a_command_cannot_fake_a_question_above_what_fits() {
    for (asks, answers) in too_long::faking(80) {
        let mut lines: Vec<String> = (0..40).map(|n| format!("echo step {n}")).collect();
        (lines[10], lines[30]) = (asks, answers);
        let q = question(&ask(&lines.join("\n")), Screen::SMALLEST);
        assert_eq!(too_long::asked_and_answered(&q), (1, 1), "{q}");
    }
}

/// Nor can a command that fits: one that wraps is drawn in numbered rows
/// haest wraps itself, as a cut one is, so none of it starts a row. The
/// two lines of each of [`too_long::faking`] alone, which fit 80 by 24
/// uncut, start none.
#[test]
fn a_command_that_fits_cannot_fake_a_question() {
    for command in too_long::faking_lines(80) {
        let q = question(&ask(&command), Screen::SMALLEST);
        assert!(!q.contains('⟨'), "cut: {q}");
        assert_eq!(too_long::asked_and_answered(&q), (1, 1), "{q}");
    }
}

/// Nor can a description, which haest or a mod writes and the question
/// draws as written: its first line is measured after `Allow <tool>? `,
/// and one that a terminal would wrap there, or a line after it that
/// would wrap, goes under `Allow <tool>?` in rows haest wraps itself,
/// each after the indent. The two lines of each of [`too_long::faking`]
/// as a description, or one line of 60 to 80 `#` then
/// `[y]es / [a]lways / [N]o: y` (68 ends where `[y]es` starts a row of 80
/// after `Allow Bash? `), start none.
#[test]
fn a_description_cannot_fake_a_question() {
    let one = (60..=80).map(|n| format!("{}[y]es / [a]lways / [N]o: y", "#".repeat(n)));
    for description in too_long::faking_lines(80).chain(one) {
        let q = question(&ApprovalRequest::new("Bash", description), Screen::SMALLEST);
        assert!(!q.contains('⟨'), "cut: {q}");
        assert_eq!(too_long::asked_and_answered(&q), (1, 1), "{q}");
    }
}

/// Nor can a tool's name, which the model picks for a mod's reload ask
/// (the mod file's path): one that a terminal would wrap after `Allow `,
/// or that holds a line end or is cut, goes on lines of its own above
/// what is asked, under a heading of haest's, in rows haest wraps itself,
/// and `Allow it?` asks. With each of [`too_long::faking_names`] as the
/// name, on a screen 80 wide or 100, one row asks and one is the
/// answer's.
#[test]
fn a_tool_name_cannot_fake_a_question() {
    let reload = "haest wants to load this new mod file: it runs with haest's trust from the next model call";
    for name in too_long::faking_names() {
        let req = ApprovalRequest::new(name, reload).with_input_preview("export default {};");
        for (on, cols) in [(Screen::SMALLEST, 80), (too_long::SCREEN, 100)] {
            let q = question(&req, on);
            let drawn = q.replace('\n', "\n    ");
            let faked = too_long::asked_and_answered_on(&q, cols);
            assert_eq!(faked, (1, 1), "{cols} wide:\n    {drawn}");
        }
    }
}

/// Nor a tool's name that ends on the last column of the row `Allow `
/// starts: the `?` after it would push its last word to start the next
/// row in the TUI's pane. With each of [`too_long::filling`] as the name,
/// with a description and with none, on a screen of each of
/// [`too_long::WIDTHS`] or 100 wide, one row asks and one is the
/// answer's.
#[test]
fn a_tool_name_that_fills_its_row_cannot_fake_a_question() {
    for name in too_long::filling() {
        for description in [too_long::TIDY, ""] {
            let req = ApprovalRequest::new(&name, description);
            for cols in too_long::WIDTHS.into_iter().chain([100]) {
                let q = question(&req, Screen::new(cols, 24));
                let drawn = q.replace('\n', "\n    ");
                let faked = too_long::asked_and_answered_on(&q, cols);
                assert_eq!(faked, (1, 1), "{cols} wide:\n    {drawn}");
            }
        }
    }
}

/// The copy drawn whole numbers each of its lines, and what fits numbers
/// the start and the end it keeps the same way, so each can be found in
/// the copy above: every numbered line of what fits is the line so
/// numbered above, the first and the last among them.
#[test]
fn what_fits_is_numbered_as_the_copy_above() {
    let q = question(&ask(&script()), Screen::SMALLEST);
    let whole = too_long::whole_copy(&q);
    let all = too_long::numbered_lines(&q);
    let fit = &all[whole.len()..];
    let numbers: Vec<usize> = whole.iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, (1..=40).collect::<Vec<_>>(), "{q}");
    assert!(fit.first().is_some_and(|(n, _)| *n == 1), "{q}");
    assert!(fit.last().is_some_and(|(n, _)| *n == 40), "{q}");
    for (n, line) in fit {
        assert_eq!(&whole[n - 1].1, line, "line {n}: {q}");
    }
}

/// A command longer than the copy drawn whole above may be (500 rows)
/// says in the count of what fits how much of it is shown nowhere here:
/// the lines the copy above leaves out.
#[test]
fn a_count_says_how_much_is_shown_nowhere() {
    let lines: Vec<String> = (0..5000).map(|n| format!("echo step {n}")).collect();
    let q = question(&ask(&lines.join("\n")), Screen::SMALLEST);
    let nowhere = 5000 - too_long::whole_copy(&q).len();
    let count = q.lines().rfind(|l| l.contains("shown above"));
    let said = count.map(too_long::numbers).unwrap_or_default();
    assert!(
        said.contains(&nowhere),
        "{nowhere} shown nowhere: {count:?}"
    );
}

/// A command megabytes long never floods the scrollback: what is drawn
/// whole above is bounded, and the counts say the command's true size.
#[test]
fn a_command_megabytes_long_is_drawn_bounded_and_counted_true() {
    let huge = format!("echo {}; rm -rf ~", "x".repeat(5_000_000));
    let q = question(&ask(&huge), Screen::SMALLEST);
    let rows = too_long::rows(&q, 80);
    assert!(rows <= 600, "{rows} rows");
    let (_, shown) = on_the_screen(&q, 80, 16);
    let lines = too_long::numbered_lines(shown);
    let start = lines
        .first()
        .is_some_and(|(_, l)| l.starts_with("echo xxx"));
    let end = lines
        .last()
        .is_some_and(|(_, l)| l.ends_with("x; rm -rf ~"));
    assert!(start && end, "{shown}");
    let most = too_long::numbers(&q).into_iter().max().unwrap_or(0);
    assert!(most > 4_900_000, "the most any count says: {most}");
}

/// A description that takes one row leaves the rest to the command: a
/// 12-line script beside it shows whole on 80 by 24, once.
#[test]
fn a_short_description_leaves_its_rows_to_the_command() {
    let lines: Vec<String> = (0..12).map(|n| format!("echo step {n}")).collect();
    let req = ApprovalRequest::new("Bash", "run it").with_input_preview(lines.join("\n"));
    let q = question(&req, Screen::SMALLEST);
    assert_eq!(q.matches("echo step 0\n").count(), 1, "{q}");
    assert!(lines.iter().all(|l| q.contains(l.as_str())), "{q}");
    assert!(!q.contains('⟨'), "{q}");
}

/// What is asked is the last line above the answer: nothing after it, a
/// command of 3 lines or of 505 characters above it as well.
#[test]
fn what_is_asked_is_the_last_line_above_the_answer() {
    let long = format!("echo {}", "ab".repeat(250));
    for command in ["cd ./build\nrm -rf ./out\nls", &long, "rm -rf ./build"] {
        let req = ApprovalRequest::new("Bash", "it deletes files").with_input_preview(command);
        let q = on_screen(&req);
        let (above, _) = q.rsplit_once('\n').expect("the answer's own line");
        assert!(above.ends_with("\nAllow Bash? it deletes files"), "{q}");
    }
}

/// A no-break space or a carriage return at the end of a command is part
/// of its last word to a shell (`rm -rf ./build\r` removes `./build\r`),
/// so it shows, as its escape.
#[test]
fn a_command_ending_in_a_no_break_space_or_carriage_return_shows_it() {
    for (end, escape) in [('\u{a0}', r"\u{a0}"), ('\r', r"\r")] {
        let q = on_screen(&ask(&format!("rm -rf ./build{end}")));
        assert!(q.contains(&format!("rm -rf ./build{escape}")), "{q}");
    }
}

/// On a narrow screen a count takes more than a row, and on a short one
/// there is no room for a start, a count and an end: what is asked still
/// keeps to the rows above the pane and a row to spare, or, on a screen
/// too short for that, to 4 rows that hold `Allow Bash?` and the count.
#[test]
fn the_question_keeps_to_a_narrow_or_short_screens_rows() {
    let screens = [
        (80, 24),
        (40, 24),
        (30, 24),
        (20, 24),
        (80, 12),
        (80, 3),
        (30, 6),
    ];
    for (cols, rows) in screens {
        for (description, start, end) in too_long::descriptions() {
            let q = question(
                &ApprovalRequest::new("Bash", description),
                Screen::new(cols, rows),
            );
            let room = rows.saturating_sub(8).max(4);
            let (_, shown) = on_the_screen(&q, cols, room);
            let at = format!("{cols}x{rows}");
            assert!(
                shown.contains("Allow Bash?"),
                "{at}: not asked on the screen:\n{q}"
            );
            if rows >= 24 {
                assert!(shown.contains(start), "{at}: no start {start:?}:\n{shown}");
                assert!(shown.contains(end), "{at}: no end {end:?}:\n{shown}");
            }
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
