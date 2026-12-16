//! The one shape of news the model gets that did not come from the human
//! (a background job's end, a Monitor's lines, a background subagent's
//! answer, a background Code program's result): Claude Code's own
//! `<task-notification>` block (T172). It reaches the model as a user turn,
//! so a host that draws user turns tells it from the human's words by this
//! block, as it does Claude Code's.
//!
//! One element per line, in a fixed order; an optional element that is
//! absent is left out. Every element's text is escaped (`&`, `<`, `>` as
//! entities), and each character XML 1.0 cannot hold (a control character
//! other than tab, newline and carriage return; U+FFFE; U+FFFF) becomes
//! U+FFFD, so the block is a well-formed XML 1.0 element and nothing a job
//! printed can close it or open another. A carriage return stays as it
//! was printed, which an XML parser reads back as a newline.

use std::fmt::Write as _;

/// How a background task ended: the block's `<status>`. A Monitor's event
/// has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    /// It ended on its own, as it should.
    Completed,
    /// It ended on its own, in a failure (a non-zero exit, a throw, an
    /// error).
    Failed,
    /// Something stopped it: a kill, its time limit, a flood.
    Killed,
}

impl TaskStatus {
    /// The word Claude Code writes in `<status>`.
    const fn word(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Killed => "killed",
        }
    }
}

/// One `<task-notification>` block, built then [`render`](Self::render)ed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct TaskNotification {
    task_id: String,
    status: Option<TaskStatus>,
    summary: String,
    note: Option<String>,
    result: Option<String>,
    event: Option<String>,
}

impl TaskNotification {
    /// News of task `task_id` (a job's `b1`, a subagent's name, a
    /// program's `c1`), said in one line (`summary`).
    pub fn new(task_id: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            task_id: task_id.into(),
            status: None,
            summary: summary.into(),
            note: None,
            result: None,
            event: None,
        }
    }

    /// The same, saying how it ended.
    pub fn with_status(mut self, status: TaskStatus) -> Self {
        self.status = Some(status);
        self
    }

    /// The same, with a note beside the summary.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// The same, with what the task gave back (an answer, a printout).
    pub fn with_result(mut self, result: impl Into<String>) -> Self {
        self.result = Some(result.into());
        self
    }

    /// The same, with the lines a Monitor heard.
    pub fn with_event(mut self, event: impl Into<String>) -> Self {
        self.event = Some(event.into());
        self
    }

    /// The block, as the model reads it.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::from("<task-notification>\n");
        let mut element = |tag: &str, text: &str| {
            let _ = writeln!(out, "<{tag}>{}</{tag}>", escaped(text));
        };
        element("task-id", &self.task_id);
        if let Some(status) = self.status {
            element("status", status.word());
        }
        element("summary", &self.summary);
        let optional = [
            ("note", &self.note),
            ("result", &self.result),
            ("event", &self.event),
        ];
        for (tag, text) in optional {
            if let Some(text) = text {
                element(tag, text);
            }
        }
        out.push_str("</task-notification>");
        out
    }
}

/// The summary of the block `text` is, unescaped: what a host announces it
/// by. None when `text` is no [`TaskNotification`]'s block.
#[must_use]
pub fn summary_of(text: &str) -> Option<String> {
    let body = text.trim_start().strip_prefix("<task-notification>\n")?;
    let (_, rest) = body.split_once("\n<summary>")?;
    let (summary, _) = rest.split_once("</summary>")?;
    Some(unescaped(summary))
}

/// Element text read back: [`escaped`] undone.
pub(crate) fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// `text` as XML 1.0 element text: `&`, `<` and `>` as entities, and each
/// character XML 1.0 cannot hold (a control character other than tab,
/// newline and carriage return, such as the ESC of colored output; U+FFFE;
/// U+FFFF) as U+FFFD.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => out.push(char::REPLACEMENT_CHARACTER),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
