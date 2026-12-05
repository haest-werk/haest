//! An approval ask's text as a front end draws it ([`approval_text`], and
//! [`approval_preview`] where padding could hide part of it), and the part
//! of its escape every text a terminal draws goes through ([`inert`]).

use std::borrow::Cow;

/// `text`, an approval ask's tool name, description or preview, as a front
/// end draws it for the human to decide on: what could hide or reorder
/// part of it shows as an escape.
///
/// Every control character but a newline, every bidi control, every
/// character that draws as nothing or as blank cells (zero-width and
/// default-ignorable characters, the Hangul fillers, the blank braille
/// pattern), and every whitespace character but a space and a newline
/// shows as its escape (`\r`, `\u{202e}`, `\u{3164}`). A tab shows as
/// `⟨tab⟩`, the word break a shell makes of it: `\t` would read as the
/// letter `t` in a command. An escape is printable, so a second pass
/// changes nothing, and text with nothing to escape comes back borrowed.
///
/// Letters stay as they are, right-to-left ones included. Where text is
/// laid out by the bidi algorithm (a window, an editor, a terminal that
/// does it), the neutral characters between two right-to-left letters are
/// drawn right to left with them: `rm ./א/../ב` shows as `rm ./ב/../א`.
/// Digits there move with them too, a number keeping its own order:
/// `rm ./א/12/ב` shows as `rm ./ב/12/א` (docs/limitations.md).
///
/// A terminal, a window and a web page alike draw an ask's text through
/// it, as do the peers that read it off the wire (haest-wire's
/// `approval_ask` frame).
///
/// # Examples
///
/// ```
/// use haest_mods::approval_text;
///
/// // A right-to-left override would draw `rm -rf ~` reversed.
/// assert_eq!(approval_text("echo \u{202e}~ fr- mr"), r"echo \u{202e}~ fr- mr");
/// // A Hangul filler draws as a blank cell: a run of them pushes the rest
/// // of a command out of sight.
/// assert_eq!(approval_text("ls\u{3164}; rm -rf ~"), r"ls\u{3164}; rm -rf ~");
/// assert_eq!(approval_text("cut -f2\t-d,"), "cut -f2⟨tab⟩-d,");
/// assert_eq!(approval_text("rm -rf build\nls"), "rm -rf build\nls");
/// ```
#[must_use]
pub fn approval_text(text: &str) -> Cow<'_, str> {
    escaped(text, shown_escaped)
}

/// A character [`approval_text`] shows as its escape.
fn shown_escaped(c: char) -> bool {
    acts(c) || blank(c) || c == '\t' || (c.is_whitespace() && !c.is_ascii())
}

/// The line for a call an earlier ALWAYS let through without asking: the
/// ask's tool name and description as [`approval_text`], as the approval
/// question showed them when the human pressed ALWAYS.
#[must_use]
pub fn allowed_always(tool_name: &str, description: &str) -> String {
    format!(
        "Allowed {} (always): {}",
        approval_text(tool_name),
        approval_text(description)
    )
}

/// `text` with nothing in it a terminal acts on: every control character
/// but a newline and a tab, and every bidi control and zero-width
/// character ([`hides`]), as its escape (`\u{1b}`, `\r`, `\u{202e}`). For every
/// text a terminal draws, where [`approval_text`] would escape too much (a
/// tab, a no-break space, an emoji's variation selector). Text with
/// nothing to escape comes back borrowed.
#[must_use]
pub fn inert(text: &str) -> Cow<'_, str> {
    escaped(text, acts)
}

/// A character a terminal acts on, or one that reorders or hides text:
/// every control character but a newline and a tab, and what [`hides`].
fn acts(c: char) -> bool {
    hides(c) || (c.is_control() && c != '\n' && c != '\t')
}

/// Bidi controls and zero-width characters: they reorder text or hide it.
/// U+2065, unassigned between them, is default-ignorable: a terminal draws
/// it as nothing too.
#[must_use]
pub fn hides(c: char) -> bool {
    matches!(c,
        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Not whitespace, yet drawn as blank cells or as nothing: the Hangul
/// fillers, the blank braille pattern, the musical null notehead, and the
/// default-ignorable code points [`hides`] leaves out.
fn blank(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{206a}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d159}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{e0000}'..='\u{e0fff}')
}

/// A tab as [`approval_text`] shows it: the word break a shell makes of it.
const TAB: &str = "⟨tab⟩";

/// `text` with every character `escapes` holds for as its escape (a tab
/// as [`TAB`]), borrowed when it holds for none.
fn escaped(text: &str, escapes: impl Fn(char) -> bool) -> Cow<'_, str> {
    if !text.chars().any(&escapes) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            c if !escapes(c) => out.push(c),
            '\t' => out.push_str(TAB),
            c => out.extend(c.escape_default()),
        }
    }
    Cow::Owned(out)
}

/// Spaces and tabs: what indents a line.
fn pads(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// Padding: a space, or a character [`approval_text`] shows as its escape
/// (a tab, a `\r`, a no-break space, a Hangul filler). A run of them pushes
/// the rest of its line out of sight.
fn fills(c: char) -> bool {
    c == ' ' || shown_escaped(c)
}

/// Drawn as blank cells or as nothing: a line of these alone is blank.
fn draws_blank(c: char) -> bool {
    c.is_whitespace() || blank(c) || hides(c)
}

/// `text`, an approval ask's preview (a command whole, a file's content), as
/// a front end draws it where padding could push the rest out of sight: a
/// box the human scrolls, a dialog that does not wrap, a line cut at its
/// end. Its padding is counted instead of drawn, then it is
/// [`approval_text`].
///
/// More than 2 blank lines in a row show as one `⟨n blank lines⟩` line; a
/// line of characters that draw blank or as nothing (a CRLF line's `\r`, a
/// no-break space, a Hangul filler) is blank too. More than 8 characters of
/// padding in a row (spaces, and what shows as an escape) show counted:
/// `⟨n spaces⟩`, `⟨n tabs⟩` or `⟨n spaces and tabs⟩`, `⟨n × \u{3164}⟩` for a
/// run of one other character, and `⟨n of space, \u{a0}⟩` for a mix (the
/// first 4 it holds, then `…`). An indentation of spaces and tabs up to 40
/// columns stays as it is, so a script's nesting reads as written. Bash
/// does not care how much space separates its words, and inside quotes the
/// count says how many of what are there.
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

/// A run of blank lines into `out`, as it is or counted.
fn blank_lines(out: &mut Vec<String>, run: &mut Vec<&str>) {
    if run.len() > 2 {
        out.push(format!("⟨{} blank lines⟩", run.len()));
    } else {
        out.extend(run.iter().map(|l| counted_padding(l)));
    }
    run.clear();
}

/// A line's indentation up to this many columns is drawn as it is: a
/// script's nesting reads as written, and no more than a row of it can stand
/// before a line.
const INDENT: usize = 40;

/// `line` with its indentation past [`INDENT`] columns, and each run of more
/// than 8 characters of padding ([`fills`]) after it, counted. A tab is as
/// wide as [`TAB`].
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
    let mut run = String::new();
    for c in body.chars() {
        if fills(c) {
            run.push(c);
        } else {
            out.push_str(&counted(&run));
            run.clear();
            out.push(c);
        }
    }
    out + &counted(&run)
}

/// A run of padding: as it is up to 8 characters, counted past that with
/// what it holds, as [`approval_preview`] says.
fn counted(run: &str) -> String {
    let n = run.chars().count();
    if n <= 8 {
        return run.to_owned();
    }
    // What the run holds, in order, up to one past the 4 a count names.
    let mut held: Vec<char> = Vec::new();
    for c in run.chars() {
        if !held.contains(&c) {
            held.push(c);
            if held.len() > 4 {
                break;
            }
        }
    }
    match held[..] {
        [' '] => format!("⟨{n} spaces⟩"),
        ['\t'] => format!("⟨{n} tabs⟩"),
        [' ', '\t'] | ['\t', ' '] => format!("⟨{n} spaces and tabs⟩"),
        [c] => format!("⟨{n} × {}⟩", c.escape_default()),
        _ => {
            let named: Vec<String> = held.iter().take(4).map(|&c| named(c)).collect();
            let more = if held.len() > 4 { ", …" } else { "" };
            format!("⟨{n} of {}{more}⟩", named.join(", "))
        }
    }
}

/// A character of padding as a count names it: `space`, `tab`, or its escape.
fn named(c: char) -> String {
    match c {
        ' ' => "space".to_owned(),
        '\t' => "tab".to_owned(),
        c => c.escape_default().to_string(),
    }
}

#[cfg(test)]
mod tests;
