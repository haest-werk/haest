use super::*;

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

/// `padded` as [`approval_preview`] draws it shows `rm -rf ~` within its
/// first 3 lines and 60 characters of its line: its padding was counted.
fn counted_before_the_payload(padded: &str) {
    let shown = approval_preview(padded);
    let at = shown.find("rm -rf ~").expect("the payload shows");
    let line_start = shown[..at].rfind('\n').map_or(0, |i| i + 1);
    assert!(shown[..at].lines().count() <= 3, "{shown:?}");
    assert!(shown[line_start..at].chars().count() < 60, "{shown:?}");
}

/// Padding drawn as escapes pushes what follows it out of sight as spaces
/// do: blank lines ended CRLF (each holds a `\r`), and runs of Hangul
/// fillers, no-break spaces, or those mixed with spaces, carriage returns
/// and blank lines. Each is counted.
#[test]
fn padding_drawn_as_escapes_is_counted() {
    let cases = [
        format!("make\r\n{}rm -rf ~", "\r\n".repeat(300)),
        format!("ls{}; rm -rf ~", "\u{3164}".repeat(3000)),
        format!("ls{}; rm -rf ~", "\u{a0}".repeat(3000)),
        format!("ls{}; rm -rf ~", " \u{3164}\u{a0}\r".repeat(1000)),
        format!("make\n{}rm -rf ~", "\u{3164}\u{a0}\r\n".repeat(300)),
        format!(
            "ls{}; rm -rf ~",
            "\u{3164}\u{a0}\u{2800}\u{200b}\u{e0041}\t".repeat(500)
        ),
    ];
    for padded in cases {
        counted_before_the_payload(&padded);
    }
}

/// A character that draws in no column of its own never splits a count:
/// one every 8 spaces or Hangul fillers, or alone on each of 300 lines,
/// still pads. A combining acute (U+0301) and the Khitan filler (U+16FE4)
/// are left as they are; the interlinear annotation marks (U+FFF9..FFFB),
/// the Syriac abbreviation mark (U+070F) and the Egyptian vertical joiner
/// (U+13430) are escaped. Each split every run before.
#[test]
fn what_draws_in_no_column_never_splits_a_count() {
    let quiet = [
        '\u{301}',
        '\u{16fe4}',
        '\u{fff9}',
        '\u{fffa}',
        '\u{fffb}',
        '\u{70f}',
        '\u{13430}',
    ];
    for c in quiet {
        counted_before_the_payload(&format!(
            "ls{}; rm -rf ~",
            format!("        {c}").repeat(375)
        ));
        let filled = format!("{}{c}", "\u{3164}".repeat(8));
        counted_before_the_payload(&format!("ls{}; rm -rf ~", filled.repeat(375)));
        counted_before_the_payload(&format!("make\n{}rm -rf ~", format!("{c}\n").repeat(300)));
    }
}

/// Every character that draws in no column of its own pads a run it sits
/// in, whatever it is: none splits one.
#[test]
fn nothing_that_draws_in_no_column_splits_a_run() {
    for c in ('\0'..=char::MAX).filter(|&c| draws_no_column(c)) {
        counted_before_the_payload(&format!(
            "ls{}; rm -rf ~",
            format!("        {c}").repeat(20)
        ));
    }
}

/// A count never hides where a word starts. `rm -rf build<junk> ~` deletes
/// the home directory, and `rm -rf build<junk>~` one file whose name ends
/// in `~`: the two render differently, the space before `~` drawn.
#[test]
fn a_count_shows_where_a_word_starts() {
    let junk = "\u{200b}\u{200c}\u{200d}\u{2060}\u{feff}\u{200b}\u{200b}\u{200b}";
    let deletes_home = approval_preview(&format!("rm -rf build{junk} ~"));
    let one_word = approval_preview(&format!("rm -rf build{junk}\u{200b}~"));
    assert_ne!(deletes_home, one_word);
    assert!(deletes_home.ends_with(" ~"), "{deletes_home}");
}

/// A word break at the start of a run of padding, at its end, inside it,
/// or nowhere in it: each renders differently, so the words on either side
/// of the run read as they split. A space or a tab breaks a shell's words;
/// an ideographic space (U+3000) and U+FEFF break JavaScript's.
#[test]
fn where_a_run_breaks_a_word_shows() {
    let half = "\u{3164}\u{a0}\u{200b}\u{2800}\u{e0041}";
    let (rest, junk) = (half.repeat(2), half.repeat(3));
    for gap in [" ", "\t", "  \t ", "\u{3000}", "\u{feff}"] {
        let shown: Vec<String> = [
            format!("{gap}{junk}"),
            format!("{junk}{gap}"),
            format!("{half}{gap}{rest}"),
            junk.clone(),
        ]
        .iter()
        .map(|run| approval_preview(&format!("rm -rf build{run}~")))
        .collect();
        for (i, a) in shown.iter().enumerate() {
            for b in &shown[i + 1..] {
                assert_ne!(a, b, "{gap:?}");
            }
        }
    }
}

/// A count names every kind of whitespace it holds, before anything else
/// and never behind `…`: a line's end (`\r`, U+2028) in a run ends a
/// JavaScript `//` comment, and what follows it runs. U+FEFF is a space to
/// JavaScript.
#[test]
fn a_count_names_every_line_end_and_word_break_it_holds() {
    let junk = "\u{200b}\u{200c}\u{200d}\u{2060}\u{3164}";
    let breaks =
        ('\0'..='\u{ffff}').filter(|&c| (c.is_whitespace() || c == '\u{feff}') && c != '\n');
    for c in breaks {
        let shown = approval_preview(&format!("// ok{junk}{c}{junk}evil()"));
        assert!(
            shown.contains(&named(c)),
            "{} in {shown}",
            c.escape_unicode()
        );
    }
}

/// Lines that draw blank but hold more than spaces and tabs are counted
/// with what they hold: a line of Hangul fillers is a command to a shell
/// and a name to JavaScript, no blank line.
#[test]
fn a_count_of_blank_lines_names_what_else_they_hold() {
    let blank = approval_preview("make\n\n\n\n\n\nls");
    let filler = approval_preview("make\n\n\n\u{3164}\n\n\nls");
    assert_ne!(blank, filler);
    assert!(filler.contains(r"\u{3164}"), "{filler}");
}

/// Up to 8 of an escaped character in a row show as they are, each as its
/// escape, and a line of escaped whitespace among 2 others is drawn.
#[test]
fn a_short_run_of_escaped_padding_shows_as_it_is() {
    let shown = approval_preview("ls\u{3164}\u{a0}\u{a0}; x\r\n\r\ny");
    assert_eq!(
        shown,
        r"ls\u{3164}\u{a0}\u{a0}; x\r".to_owned() + "\n\\r\ny"
    );
}

/// What the preview draws, it draws again as it is: a host that holds
/// drawn text (haest-cli's, cut to fit a terminal) makes a `Previewed` of
/// it with nothing changed. Padding of every kind, blank lines, escapes,
/// a pile of marks, a tab and an indentation, at their limits and past.
#[test]
fn the_preview_of_a_preview_is_the_same() {
    let texts = [
        format!("make{}rm -rf ~", "\n".repeat(300)),
        format!("ls{}; rm -rf ~", " ".repeat(300)),
        format!("ls{}; x{}y", " ".repeat(8), "\u{3164}".repeat(8)),
        format!("ls{}; rm -rf ~", "\u{3164}".repeat(3000)),
        format!("rm -rf build{} ~", "\u{200b}\u{2060}".repeat(5)),
        format!("e{}\n{}if x\n\n\nfi", "\u{0301}".repeat(9), " ".repeat(40)),
        "cut -f2\t-d,\r\n\r\n\r\n\r\ny \u{202e}~ fr- mr".to_owned(),
        format!("a\n\u{3164}\n\n{}b", "\t".repeat(12)),
    ];
    for text in texts {
        let once = approval_preview(&text);
        assert_eq!(approval_preview(&once), once, "{text:?}");
    }
}
