//! An approval ask's preview with its padding counted
//! ([`approval_preview`]).

use std::mem;

use unicode_width::UnicodeWidthChar;

use super::{TAB, approval_text, blank, piled, shown_escaped};

/// `text`, an approval ask's preview (a command whole, a file's content), as
/// a front end draws it where padding could push the rest out of sight: a
/// box the human scrolls, a dialog that does not wrap, a line cut at its
/// end. Its padding is counted instead of drawn, then it is
/// [`approval_text`].
///
/// More than 2 blank lines in a row show as one `⟨n blank lines⟩` line. A
/// line of characters that draw blank, as nothing or in no column of their
/// own (a CRLF line's `\r`, a no-break space, a Hangul filler, a combining
/// mark) counts among them, and the count names what such lines hold beside
/// spaces and tabs: `⟨n lines of \r⟩`. A shell runs a line of Hangul
/// fillers as a command.
///
/// More than 8 characters of padding in a row (spaces, and what shows as an
/// escape) show counted: `⟨n spaces⟩`, `⟨n tabs⟩` or `⟨n spaces and tabs⟩`,
/// `⟨n × \u{3164}⟩` for a run of one other character, and
/// `⟨n of space, \u{a0}⟩` for a mix. A character that draws in no column of
/// its own between two of them (a combining mark) is counted with them, so
/// it never splits a run. A mix names every kind of whitespace it holds
/// first (a space, a tab, a line's end such as `\r` or U+2028, and U+FEFF,
/// which JavaScript reads as a space), then the rest up to 4 kinds in all,
/// then `…`. The whitespace and U+FEFF at either end of a run are drawn, or
/// counted, apart from the rest. So a count always says whether its run
/// splits words or ends a line, and a word break at either end of it shows
/// where it is: what a count leaves out is how many of each kind it holds,
/// and their order inside it.
///
/// An indentation of spaces and tabs up to 40 columns stays as it is, so a
/// script's nesting reads as written.
///
/// # Examples
///
/// ```
/// use haest_mods::approval_preview;
///
/// // Blank lines before the command that runs would push it out of sight.
/// let padded = format!("make{}rm -rf ~", "\n".repeat(300));
/// assert_eq!(approval_preview(&padded), "make\n⟨299 blank lines⟩\nrm -rf ~");
/// let padded = format!("ls{}; rm -rf ~", " ".repeat(300));
/// assert_eq!(approval_preview(&padded), "ls⟨300 spaces⟩; rm -rf ~");
/// // So would characters that draw blank, each shown as its escape.
/// let padded = format!("ls{}; rm -rf ~", "\u{3164}".repeat(3000));
/// assert_eq!(approval_preview(&padded), r"ls⟨3000 × \u{3164}⟩; rm -rf ~");
/// // A count shows where a word starts: this `~` is the home directory.
/// let padded = format!("rm -rf build{} ~", "\u{200b}\u{2060}".repeat(5));
/// assert_eq!(
///     approval_preview(&padded),
///     r"rm -rf build⟨10 of \u{200b}, \u{2060}⟩ ~"
/// );
/// // And what could hide or reorder part of it shows as its escape.
/// assert_eq!(approval_preview("echo \u{202e}~ fr- mr"), r"echo \u{202e}~ fr- mr");
/// ```
#[must_use]
pub fn approval_preview(text: &str) -> String {
    approval_text(&squeezed(text)).into_owned()
}

/// `text` with its padding counted instead of drawn, as
/// [`approval_preview`] says, before it escapes it.
fn squeezed(text: &str) -> String {
    // A newline that ends the text ends its last line; it starts no blank one.
    let (lines, end) = match text.strip_suffix('\n') {
        Some(lines) => (lines, "\n"),
        None => (text, ""),
    };
    let mut out: Vec<String> = Vec::new();
    let mut blank: Vec<&str> = Vec::new();
    for line in lines.split('\n') {
        if line.chars().all(draws_blank) {
            blank.push(line);
            continue;
        }
        blank_lines(&mut out, &mut blank);
        out.push(counted_padding(line));
    }
    blank_lines(&mut out, &mut blank);
    out.join("\n") + end
}

/// A run of blank lines into `out`: as they are up to 2, past that one line
/// that counts them and names what they hold beside spaces and tabs.
fn blank_lines(out: &mut Vec<String>, run: &mut Vec<&str>) {
    let run = mem::take(run);
    if run.len() > 2 {
        let held = kinds(run.iter().flat_map(|l| l.chars()).filter(|&c| !pads(c)));
        out.push(if held.is_empty() {
            format!("⟨{} blank lines⟩", run.len())
        } else {
            format!("⟨{} lines of {}⟩", run.len(), names(&held))
        });
    } else {
        out.extend(run.iter().map(|l| counted_padding(l)));
    }
}

/// A line's indentation up to this many columns is drawn as it is: a
/// script's nesting reads as written, and no more than a row of it can stand
/// before a line.
const INDENT: usize = 40;

/// `line` with its indentation past [`INDENT`] columns, and each run of more
/// than 8 characters of padding ([`fills`]) after it, counted. A tab is as
/// wide as [`TAB`]. The marks piled on one character past the 4th
/// ([`piled`]) are padding: [`approval_text`] shows each as its escape.
fn counted_padding(line: &str) -> String {
    let body = line.trim_start_matches(pads);
    let indent = &line[..line.len() - body.len()];
    let tab = TAB.chars().count();
    let width: usize = indent
        .chars()
        .map(|c| if c == '\t' { tab } else { 1 })
        .sum();
    let mut out = if width <= INDENT {
        indent.to_owned()
    } else {
        counted(indent)
    };
    // `quiet`: what draws in no column of its own right after the run.
    // Padding after it puts it inside the run; anything else, after it.
    let (mut run, mut quiet) = (String::new(), String::new());
    let mut marks = 0;
    for c in body.chars() {
        if piled(c, shown_escaped(c), &mut marks) || fills(c) {
            run.push_str(&mem::take(&mut quiet));
            run.push(c);
        } else if !run.is_empty() && draws_no_column(c) {
            quiet.push(c);
        } else {
            out.push_str(&counted_run(&mem::take(&mut run)));
            out.push_str(&mem::take(&mut quiet));
            out.push(c);
        }
    }
    out + &counted_run(&run) + &quiet
}

/// A run of padding counted, what [`breaks`] a word at either end of it
/// apart from the rest: where a word ends or starts shows.
fn counted_run(run: &str) -> String {
    let rest = run.trim_start_matches(breaks);
    let middle = rest.trim_end_matches(breaks);
    let (lead, trail) = (&run[..run.len() - rest.len()], &rest[middle.len()..]);
    counted(lead) + &counted(middle) + &counted(trail)
}

/// A run of padding: as it is up to 8 characters, counted past that with
/// what it holds, as [`approval_preview`] says.
fn counted(run: &str) -> String {
    let n = run.chars().count();
    if n <= 8 {
        return run.to_owned();
    }
    let kinds = kinds(run.chars());
    match kinds[..] {
        [' '] => format!("⟨{n} spaces⟩"),
        ['\t'] => format!("⟨{n} tabs⟩"),
        [' ', '\t'] | ['\t', ' '] => format!("⟨{n} spaces and tabs⟩"),
        [c] => format!("⟨{n} × {}⟩", named(c)),
        _ => format!("⟨{n} of {}⟩", names(&kinds)),
    }
}

/// The characters `chars` holds, once each, as a count names them: every
/// one that [`breaks`] in the order they come, then the others, no more
/// than 5 of them (one past the 4 [`names`] shows at most).
fn kinds(chars: impl IntoIterator<Item = char>) -> Vec<char> {
    let (mut held, mut others) = (Vec::new(), Vec::new());
    for c in chars {
        if breaks(c) {
            if !held.contains(&c) {
                held.push(c);
            }
        } else if others.len() < 5 && !others.contains(&c) {
            others.push(c);
        }
    }
    held.append(&mut others);
    held
}

/// Ends a word or a line to a shell or a script: whitespace, and U+FEFF,
/// which JavaScript reads as a space.
fn breaks(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// [`kinds`] as a count lists them: every one that [`breaks`], then the
/// others up to 4 kinds in all, then `…` when there are more. What breaks a
/// word or a line is never behind the `…`.
fn names(kinds: &[char]) -> String {
    let breaking = kinds.iter().take_while(|&&c| breaks(c)).count();
    let shown = breaking.max(4).min(kinds.len());
    let mut names: Vec<String> = kinds[..shown].iter().map(|&c| named(c)).collect();
    if shown < kinds.len() {
        names.push("…".to_owned());
    }
    names.join(", ")
}

/// A character of padding as a count names it: `space`, `tab`, or its escape.
fn named(c: char) -> String {
    match c {
        ' ' => "space".to_owned(),
        '\t' => "tab".to_owned(),
        c => c.escape_default().to_string(),
    }
}

/// Spaces and tabs: what indents a line, and what splits a shell's words.
fn pads(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// Padding: a space, or a character [`approval_text`] shows as its escape
/// (a tab, a `\r`, a no-break space, a Hangul filler). A run of them pushes
/// the rest of its line out of sight.
fn fills(c: char) -> bool {
    c == ' ' || shown_escaped(c)
}

/// Drawn as blank cells, as nothing, or in no column of its own: a line of
/// these alone is blank. A bidi control or a zero-width character draws in
/// no column, so it is among them.
fn draws_blank(c: char) -> bool {
    c.is_whitespace() || blank(c) || draws_no_column(c)
}

/// Draws in no column of its own, as `unicode-width` measures it: a
/// combining mark draws on the character before it.
fn draws_no_column(c: char) -> bool {
    c.width() == Some(0)
}

#[cfg(test)]
mod tests;
