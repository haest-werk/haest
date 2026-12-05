//! A mod's ask for the human's Allow / Deny ([`ApprovalRequest`]), the
//! answer ([`ApprovalDecision`]), and its text as a front end draws it
//! ([`approval_text`]).

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

/// An Allow / Deny prompt for the human, raised by a mod through
/// [`ModUi::ask`](crate::ModUi::ask).
///
/// A mod file builds one as the `req` of `haest.ask(req, signal)`, in
/// camelCase: `{ toolName, description, inputPreview, toolUseId?, key? }`.
/// More may come: a native mod builds one with [`new`](Self::new) and a
/// `with_*` setter per further part, the preview included, so the command
/// and the question can never be swapped.
///
/// Its tool name, description and preview come from a mod and the model's
/// tool call: a front end draws each through [`approval_text`].
///
/// ```
/// use haest_mods::ApprovalRequest;
///
/// let req = ApprovalRequest::new("Bash", "haest wants to delete files")
///     .with_input_preview("rm -rf build")
///     .with_key("rm -rf build");
/// assert_eq!(req.input_preview, "rm -rf build");
/// assert_eq!(req.key.as_deref(), Some("rm -rf build"));
/// assert_eq!(req.tool_use_id, None);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ApprovalRequest {
    /// The tool the ask is about (`Bash`); [`ApprovalGate`](crate::ApprovalGate) scopes ALWAYS to it.
    pub tool_name: String,
    /// The question, in one sentence: "haest wants to run a command that deletes files recursively".
    pub description: String,
    /// What the human reads to decide: a shell command whole (it is what
    /// runs; a cut could hide its tail), else the start of the input. A
    /// prompter shows it through [`approval_text`], never drawn raw.
    /// Empty when there is nothing to show but the question.
    pub input_preview: String,
    /// The tool call this ask holds up, when the mod knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_use_id: Option<String>,
    /// What the human's ALWAYS on this ask covers (asks with the same tool and key
    /// answer themselves); None = the description. A Bash ask uses the exact command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

impl ApprovalRequest {
    /// An ask about `tool_name`, saying `description`: no preview, tied to
    /// no tool call, and its ALWAYS keyed on the description.
    #[must_use]
    pub fn new(tool_name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            tool_name: tool_name.into(),
            description: description.into(),
            input_preview: String::new(),
            tool_use_id: None,
            key: None,
        }
    }

    /// What the human reads to decide: the command whole, else the start
    /// of the input.
    #[must_use]
    pub fn with_input_preview(mut self, preview: impl Into<String>) -> Self {
        self.input_preview = preview.into();
        self
    }

    /// The tool call this ask holds up.
    #[must_use]
    pub fn with_tool_use_id(mut self, id: impl Into<String>) -> Self {
        self.tool_use_id = Some(id.into());
        self
    }

    /// What the human's ALWAYS covers, in place of the description (a Bash
    /// ask uses the exact command).
    #[must_use]
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }
}

/// `text`, an approval ask's tool name, description or preview, as a front
/// end draws it for the human to decide on: no control character, bidi
/// control or character that draws as nothing or as blank cells is left in
/// it.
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
/// drawn right to left with them: `rm ./א/../ב` shows as `rm ./ב/../א`
/// (docs/limitations.md).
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
    escaped(text, |c| {
        acts(c) || blank(c) || c == '\t' || (c.is_whitespace() && !c.is_ascii())
    })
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

/// `text` with every character `escapes` holds for as its escape (a tab
/// as `⟨tab⟩`), borrowed when it holds for none.
fn escaped(text: &str, escapes: impl Fn(char) -> bool) -> Cow<'_, str> {
    if !text.chars().any(&escapes) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        match c {
            c if !escapes(c) => out.push(c),
            '\t' => out.push_str("⟨tab⟩"),
            c => out.extend(c.escape_default()),
        }
    }
    Cow::Owned(out)
}

haest_core::word_enum! {
    /// The human's answer to one ask: what [`ModUi::ask`](crate::ModUi::ask) returns. Its word
    /// (`"allow"`, `"deny"`) is what a mod file's `haest.ask` promise
    /// resolves to.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ApprovalDecision ("decision") {
        /// The human allowed it.
        Allow = "allow",
        /// The human refused it, did not answer in time, or the call was interrupted.
        Deny = "deny",
    }
}

#[cfg(test)]
mod tests;
