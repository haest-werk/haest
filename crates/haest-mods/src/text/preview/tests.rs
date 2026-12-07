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

/// Padding drawn as escapes pushes what follows it out of sight as spaces
/// do: blank lines ended CRLF (each holds a `\r`), and runs of Hangul
/// fillers, no-break spaces, or those mixed with spaces, carriage returns
/// and blank lines. Each is counted: what follows it shows within the
/// first 3 lines and 60 characters of its line.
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
        let shown = approval_preview(&padded);
        let at = shown.find("rm -rf ~").expect("the payload shows");
        let line_start = shown[..at].rfind('\n').map_or(0, |i| i + 1);
        assert!(shown[..at].lines().count() <= 3, "{shown:?}");
        assert!(shown[line_start..at].chars().count() < 60, "{shown:?}");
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

/// A space or a tab at the start of a run of padding, at its end, inside
/// it, or nowhere in it: each renders differently, so the words on either
/// side of the run read as they split.
#[test]
fn where_a_run_breaks_a_word_shows() {
    let half = "\u{3164}\u{a0}\u{200b}\u{2800}\u{e0041}";
    let (rest, junk) = (half.repeat(2), half.repeat(3));
    for gap in [" ", "\t", "  \t "] {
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
