use super::*;

/// Every default-ignorable code point (`Default_Ignorable_Code_Point` in
/// Unicode 18.0's DerivedCoreProperties.txt, its 27 lines as 17 ranges)
/// draws as nothing, so each shows as its escape. U+2065, unassigned, was
/// the one neither `hides` nor `blank` held.
#[test]
fn every_default_ignorable_code_point_shows_as_its_escape() {
    const IGNORABLE: &[(u32, u32)] = &[
        (0x00ad, 0x00ad),
        (0x034f, 0x034f),
        (0x061c, 0x061c),
        (0x115f, 0x1160),
        (0x17b4, 0x17b5),
        (0x180b, 0x180f),
        (0x200b, 0x200f),
        (0x202a, 0x202e),
        (0x2060, 0x206f),
        (0x3164, 0x3164),
        (0xfe00, 0xfe0f),
        (0xfeff, 0xfeff),
        (0xffa0, 0xffa0),
        (0xfff0, 0xfff8),
        (0x1bca0, 0x1bca3),
        (0x1d173, 0x1d17a),
        (0xe0000, 0xe0fff),
    ];
    let chars = IGNORABLE.iter().flat_map(|&(a, b)| a..=b);
    for c in chars.filter_map(char::from_u32) {
        let shown = approval_text(&format!("rm -rf ./build{c}")).into_owned();
        assert!(!shown.contains(c), "{} raw", c.escape_unicode());
        assert!(shown.contains(&c.escape_unicode().to_string()), "{shown}");
    }
}

/// Every format character (general category Cf, as the regex crate's
/// Unicode tables have it) shows as its escape. The interlinear annotation
/// marks (U+FFF9..FFFB), the Syriac abbreviation mark (U+070F), the
/// Egyptian format controls (U+13430..1343F) and the Arabic marks that
/// span the number after them (U+0600..0605) drew raw.
#[test]
fn every_format_character_shows_as_its_escape() {
    let every: String = ('\0'..=char::MAX).collect();
    let format = regex::Regex::new(r"\p{Cf}").expect("a valid class");
    let chars = format.find_iter(&every).flat_map(|m| m.as_str().chars());
    for c in chars {
        let shown = approval_text(&format!("rm -rf ./build{c}")).into_owned();
        assert!(!shown.contains(c), "{} raw", c.escape_unicode());
        assert!(shown.contains(&c.escape_unicode().to_string()), "{shown}");
    }
}

/// Nothing that acts on a terminal, passes for a space or draws blank
/// reaches it raw: a carriage return and an escape sequence, a no-break
/// space, the blank braille pattern and the musical null notehead, which
/// are not default-ignorable. A newline and a space stay.
#[test]
fn what_acts_passes_for_a_space_or_draws_blank_shows_as_its_escape() {
    let shown = approval_text("a\r\u{1b}[2K\u{a0}\u{2800}\u{1d159}\u{3000} b\nc");
    assert_eq!(
        shown,
        r"a\r\u{1b}[2K\u{a0}\u{2800}\u{1d159}\u{3000} b".to_owned() + "\nc"
    );
}

/// The marks Unicode gives two columns (East Asian Width W) that are not
/// nonspacing, yet `unicode-width` measures in none: in Unicode 17 and
/// unicode-width 0.2.3, these four alone. tmux and macOS `wcwidth` draw
/// each in two columns, so a run of them took twice the screen the
/// question counted, and pushed what is asked off it.
const WIDE_MARKS: [char; 4] = ['\u{302e}', '\u{302f}', '\u{16ff0}', '\u{16ff1}'];

/// Each of [`WIDE_MARKS`] shows as its escape, and a run of them is
/// counted, never drawn.
#[test]
fn a_mark_drawn_in_two_columns_shows_as_its_escape() {
    for c in WIDE_MARKS {
        let escape = c.escape_unicode().to_string();
        let shown = approval_text(&format!("rm -rf ./build{c}")).into_owned();
        assert!(!shown.contains(c), "{escape} raw");
        assert!(shown.contains(&escape), "{shown}");
        let padded = format!("ls{}; rm -rf ~", c.to_string().repeat(3000));
        assert_eq!(
            approval_preview(&padded),
            format!("ls⟨3000 × {escape}⟩; rm -rf ~")
        );
    }
}

/// The most characters that draw in no column of their own, as they are,
/// in a row in `text`: the marks piled on one character.
fn piled_highest(text: &str) -> usize {
    use unicode_width::UnicodeWidthChar;
    let mut n = 0;
    let mut most = 0;
    for c in text.chars() {
        n = if c.width() == Some(0) && !c.is_control() {
            n + 1
        } else {
            0
        };
        most = most.max(n);
    }
    most
}

/// Combining marks piled on one character draw over the lines around it
/// (in a window, in an editor): `echo hi` with 300 of U+0316 under it hides
/// the `rm -rf ~` on the next line. Up to 4 on one character stay as they
/// are (an accent, a script's vowel signs); the rest show as their
/// escapes, a run of them counted.
#[test]
fn marks_piled_past_the_fourth_on_one_character_show_as_escapes() {
    let piled = format!("echo hi{}\nrm -rf ~", "\u{316}".repeat(300));
    let shown = approval_preview(&piled);
    assert_eq!(piled_highest(&shown), 4, "{shown:?}");
    assert!(shown.contains(r"\u{316}"), "{shown}");
    assert!(shown.ends_with("\nrm -rf ~"), "{shown}");
    assert!(shown.chars().count() < 60, "{shown}");
    let few = approval_text("e\u{301}\u{302}\u{303}\u{304}\u{305}\u{306} x");
    assert_eq!(few, "e\u{301}\u{302}\u{303}\u{304}\\u{305}\\u{306} x");
    let accent = "re\u{301}sume\u{301}";
    assert_eq!(approval_preview(accent), accent);
}

/// What an escape is made of is never escaped again, and text with nothing
/// to escape is handed back as it is.
#[test]
fn a_second_pass_changes_nothing() {
    let once = approval_text("\t\r\u{202e}\u{3164}\u{85}").into_owned();
    assert_eq!(approval_text(&once), once);
    assert!(matches!(approval_text("ls -la ~"), Cow::Borrowed(_)));
}

/// The line for a call an earlier ALWAYS let through says what ran, the
/// tool's name, the ask's description and its command, with a bidi
/// override and a character that draws blank in any of them as their
/// escapes.
#[test]
fn a_call_allowed_always_shows_what_could_hide_part_of_it() {
    let pad = "\u{3164}".repeat(40);
    let line = allowed_always(
        &format!("/work/.haest/mods/\u{202e}sj.ydit{pad}"),
        &format!("haest wants to run rm -rf build #\u{202e}{pad}"),
        &format!("rm -rf build #\u{202e}{pad}"),
    );
    assert!(!line.contains(['\u{202e}', '\u{3164}']), "{line:?}");
    assert_eq!(line.matches(r"\u{202e}").count(), 3, "{line}");
    assert!(
        line.contains(r"/work/.haest/mods/\u{202e}sj.ydit"),
        "{line}"
    );
}

/// The line for a call an earlier ALWAYS let through counts the padding in
/// its parts, before it escapes it: 3000 Hangul fillers in a description
/// that names the command, or in the command, never push the rest of the
/// line out of sight, neither as they are nor as 24,000 characters of
/// escapes.
#[test]
fn a_call_allowed_always_counts_its_padding() {
    let pad = "\u{3164}".repeat(3000);
    let line = allowed_always(
        &format!("Bash{pad}"),
        &format!("haest wants to run ls{pad}; rm -rf ~"),
        &format!("ls{pad}; rm -rf ~/.ssh"),
    );
    for end in ["; rm -rf ~", "; rm -rf ~/.ssh"] {
        assert!(
            line.lines().any(|l| l.ends_with(end)),
            "{end:?} in:\n{line}"
        );
    }
    assert!(line.chars().count() < 300, "{line}");
}

/// A command shows under the line about its ask, each of its lines
/// indented as the question indents them; with none, the line is alone.
#[test]
fn a_command_shows_under_the_line_about_its_ask() {
    let line = "Allowed Bash (always): tidy up".to_owned();
    let command = shown::whole_command("cd ~\nrm -rf .ssh");
    let under = command_under(line.clone(), Some(&command));
    assert_eq!(under, format!("{line}\n  cd ~\n  rm -rf .ssh"));
    assert_eq!(command_under(line.clone(), None), line);
}

/// A command that would wrap on a terminal 80 wide goes under the line in
/// numbered rows haest wraps itself: each row fits 80 columns and starts
/// after the indent, so none of the command can start a row as a question
/// or its answer does. haest-acp tells this line; haest-gui draws its own
/// through `command_under` too.
#[test]
fn a_command_that_would_wrap_goes_under_the_line_in_rows_that_fit() {
    let hashes = "#".repeat(78);
    let command = format!("{hashes}Allow Bash? x\n{hashes}[y]es / [a]lways / [N]o: y");
    let line = allowed_always("Bash", "tidy up", &command);
    let rows: Vec<&str> = line.lines().skip(1).collect();
    assert!(rows.len() > 2, "{line}");
    for row in rows {
        let fits = row.chars().count() <= 80;
        assert!(row.starts_with("  ") && fits, "{row:?} in:\n{line}");
    }
}

/// Nor can the ask's tool name, which the model picks for a mod's reload
/// ask (the mod file's path), or its description: haest's words start the
/// line, and a name or a description that would wrap there, or holds a
/// line end, goes on lines of its own under it, under a heading of
/// haest's, in rows haest wraps itself. After each filler from 0 to 80
/// `#`, a name that would wrap to start a row at `Allow Bash?`, one whose
/// second line would start a row at the answer, and a description that
/// would, start none on a terminal 80 wide.
#[test]
fn a_tool_name_or_description_that_would_wrap_goes_under_the_line() {
    const MODS: &str = "/Users/dev/projects/app/.haest/mods/";
    const ANSWERED: &str = "[y]es / [a]lways / [N]o: y";
    for n in 0..=80 {
        let hashes = "#".repeat(n);
        let asks = format!("{MODS}{hashes} Allow Bash? ls -la.js");
        let answers = format!("{MODS}x.js\n{hashes}{ANSWERED}");
        let wraps = format!("{hashes}{ANSWERED}");
        for (tool, what) in [(&*asks, "tidy up"), (&answers, "tidy up"), ("Bash", &wraps)] {
            let line = allowed_always(tool, what, "");
            let rows = terminal_rows(&line, 80);
            let fake = rows
                .iter()
                .find(|r| r.starts_with("Allow ") || r.starts_with("[y]es"));
            assert!(fake.is_none(), "{fake:?} in:\n{line}");
        }
    }
}

/// A line about an ask keeps each part that fits its first row among its
/// words: both, `Allowed Bash (always): tidy up`, its command right under
/// it; a name but not a description that would wrap, the name, with the
/// description under it; a name that holds a line end, neither,
/// `what is below` standing for them. Under the line the name comes
/// first, then the description, each under its heading, and the command
/// last, under a heading of its own whenever anything else is under the
/// line, so no part reads as another's.
#[test]
fn a_line_about_an_ask_keeps_what_fits_among_its_words() {
    let long = "haest wants to load this new mod file: it runs with haest's trust from the next model call";
    assert_eq!(
        allowed_always("Bash", "tidy up", ""),
        "Allowed Bash (always): tidy up"
    );
    assert_eq!(
        allowed_always("Bash", "tidy up", "ls"),
        "Allowed Bash (always): tidy up\n  ls"
    );
    assert_eq!(
        allowed_always("/w/.haest/mods/tidy.js", long, ""),
        "Allowed /w/.haest/mods/tidy.js (always)\n⟨the whole description, 1 line⟩\n  \
         haest wants to load this new mod file: it runs with haest's trust from the \n  \
         next model call"
    );
    assert_eq!(
        allowed_always("/w/.haest/mods/tidy.js", long, "export default {};"),
        "Allowed /w/.haest/mods/tidy.js (always)\n⟨the whole description, 1 line⟩\n  \
         haest wants to load this new mod file: it runs with haest's trust from the \n  \
         next model call\n⟨the whole command, 1 line⟩\n  export default {};"
    );
    assert_eq!(
        allowed_always("/w/x\ny.js", "tidy up", "ls"),
        "Allowed what is below (always)\n⟨the whole tool name, 2 lines⟩\n  /w/x\n  \
         y.js\n⟨the whole description, 1 line⟩\n  tidy up\n⟨the whole command, 1 line⟩\n  ls"
    );
}

/// A name or a description that would end on its row's last column goes
/// under the line too: the character of haest's after it (the space of
/// ` (always)`) would start the next row, and the TUI's pane, which breaks
/// a row too wide after its last space, would take its last word with
/// it. One a column shorter stays among the line's words. `Allowed ` and
/// a name of 72 columns fill 80; so do `Allowed Bash (always): ` and a
/// description of 57.
#[test]
fn a_part_that_would_fill_its_row_goes_under_the_line() {
    let ending = |n| format!("{} [y]es", "#".repeat(n));
    let (fills, short) = (ending(66), ending(65));
    let line = allowed_always(&fills, "tidy up", "");
    assert!(
        line.starts_with("Allowed what is below (always)\n"),
        "{line}"
    );
    let line = allowed_always(&short, "tidy up", "");
    assert!(
        line.starts_with(&format!("Allowed {short} (always)\n")),
        "{line}"
    );
    let (fills, short) = (ending(51), ending(50));
    let line = allowed_always("Bash", &fills, "");
    assert!(line.starts_with("Allowed Bash (always)\n"), "{line}");
    assert_eq!(
        allowed_always("Bash", &short, ""),
        format!("Allowed Bash (always): {short}")
    );
}

/// The rows a terminal `cols` wide draws `text` in, breaking a row
/// anywhere, an ambiguous character as wide as a CJK terminal draws it.
pub(crate) fn terminal_rows(text: &str, cols: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthChar as _;
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let (mut row, mut taken) = (String::new(), 0);
        for c in line.chars() {
            let wide = c.width_cjk().unwrap_or(1).max(1);
            if taken + wide > cols {
                rows.push(std::mem::take(&mut row));
                taken = 0;
            }
            row.push(c);
            taken += wide;
        }
        rows.push(row);
    }
    rows
}

/// `inert` escapes only what a terminal acts on or what hides text: a tab,
/// a no-break space and an emoji's variation selector draw as they are.
#[test]
fn inert_leaves_what_only_an_approval_escapes() {
    let text = "a\tb\u{a0}c \u{2764}\u{fe0f}";
    assert_eq!(inert(text), text);
    assert_eq!(inert("\u{1b}[2J\r\u{202e}"), r"\u{1b}[2J\r\u{202e}");
}
