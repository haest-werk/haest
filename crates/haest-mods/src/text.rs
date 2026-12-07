//! An approval ask's text as a front end draws it ([`approval_text`], and
//! [`approval_preview`] where padding could hide part of it), and the part
//! of its escape every text a terminal draws goes through ([`inert`]).

mod preview;

pub use preview::approval_preview;
use std::borrow::Cow;

/// `text`, an approval ask's tool name, description or preview, as a front
/// end draws it for the human to decide on: what could hide or reorder
/// part of it shows as an escape.
///
/// Every control character but a newline, every format character
/// (general category Cf: the bidi controls, the zero-width characters),
/// every default-ignorable code point, the Hangul fillers, the blank
/// braille pattern, the musical null notehead, the marks a terminal draws
/// in two columns that `unicode-width` measures in none (U+302E), and
/// every whitespace character but a space and a newline shows as its
/// escape (`\r`, `\u{202e}`, `\u{3164}`). A tab shows as `⟨tab⟩`, the word
/// break a shell makes of it: `\t` would read as the letter `t` in a
/// command. An escape is printable, so a second pass changes nothing, and
/// text with nothing to escape comes back borrowed.
///
/// Any other character that draws in no column of its own stays as it is
/// (a combining mark draws on the character before it, as an accent);
/// [`approval_preview`] counts one with the padding it sits in.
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
/// ask's tool name and description, which may hold the command, as
/// [`approval_preview`]. Each part is counted before it is escaped: an
/// escape is no padding, so a line made of escapes can no longer be.
#[must_use]
pub fn allowed_always(tool_name: &str, description: &str) -> String {
    allowed_always_shown(&approval_preview(tool_name), &approval_preview(description))
}

/// The line [`allowed_always`] makes, of a tool name and a description a
/// host already shows as [`approval_preview`] does: haest-cli cuts them to
/// fit a terminal too.
#[must_use]
pub fn allowed_always_shown(tool: &str, what: &str) -> String {
    format!("Allowed {tool} (always): {what}")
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
/// default-ignorable code points and format characters (general category
/// Cf) [`hides`] leaves out. The few format characters that draw a sign
/// over the digits after them (U+0600) are among them.
///
/// So are the marks Unicode gives two columns that are not nonspacing, yet
/// `unicode-width` measures in none (U+302E, U+302F, U+16FF0, U+16FF1;
/// U+3164, the Hangul filler, is the one other such character): a
/// terminal draws each in two columns, so a run of them is far wider than
/// it is counted.
fn blank(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{034f}' | '\u{0600}'..='\u{0605}' | '\u{06dd}' | '\u{070f}'
        | '\u{0890}' | '\u{0891}' | '\u{08e2}' | '\u{115f}' | '\u{1160}' | '\u{17b4}'
        | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{206a}'..='\u{206f}' | '\u{2800}'
        | '\u{302e}' | '\u{302f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
        | '\u{16ff0}' | '\u{16ff1}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d159}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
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

#[cfg(test)]
mod tests;
