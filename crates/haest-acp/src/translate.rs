//! haest's tool calls, results, task list and stop reasons in the
//! protocol's words. Pure: the live stream ([`crate::forward`]) and a loaded
//! session's replay ([`crate::replay`]) both say a call this way.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use agent_client_protocol::{
    Error, ErrorCode,
    v1::schema::{
        Diff, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus, StopReason as AcpStop,
        ToolCall as AcpCall, ToolCallContent, ToolCallLocation, ToolCallStatus,
        ToolCallUpdateFields, ToolKind,
    },
};
use haest_core::{JsonMap, StopReason, ToolCall, TurnOutcome, remedy::Limit, task_board::Task};
use haest_mods::approval_preview;
use haest_wire::{TaskInfo, TaskState};
use serde_json::{Value, json};

/// The protocol's kind for a tool of haest's `kind` ([`Tool::kind`]): how a
/// client draws the call.
///
/// [`Tool::kind`]: haest_core::Tool::kind
pub(crate) fn tool_kind(kind: &str) -> ToolKind {
    match kind {
        "file.read" => ToolKind::Read,
        "file.write" | "file.edit" => ToolKind::Edit,
        "file.glob" | "text.search" | "web.search" => ToolKind::Search,
        "shell.exec" | "shell.monitor" | "shell.output" | "task.stop" | "repl.exec" => {
            ToolKind::Execute
        }
        "web.fetch" => ToolKind::Fetch,
        "task.spawn" | "todo.write" | "todo.create" | "todo.update" | "todo.get" | "todo.list" => {
            ToolKind::Think
        }
        _ => ToolKind::Other,
    }
}

/// A string input, when it is there and not empty.
fn arg<'a>(input: &'a JsonMap, key: &str) -> Option<&'a str> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// What the call does, in a line: the command a shell runs, the file a file
/// tool touches, the pattern a search looks for; else the tool's name. It
/// is what the human reads of the call, in the permission dialog too (an
/// ask is on the call the client was told), so it is [`titled`].
pub(crate) fn title(name: &str, kind: &str, input: &JsonMap) -> String {
    titled(&said(name, kind, input), tool_kind(kind))
}

/// `text` as the title of a call of `kind` is told to the client:
/// [`approval_preview`], so no run of blank lines or spaces pushes the rest
/// out of sight. Zed draws the title of a call that is neither a shell's
/// nor an edit's as Markdown, so there it is also [`as_written`]:
/// `[fmt](x).js` would show as `fmt.js`. A shell's title Zed draws as
/// plain text, and an edit's (a write's too) it escapes itself, so both
/// stay as they are: a backslash added there would show.
pub(crate) fn titled(text: &str, kind: ToolKind) -> String {
    let shown = approval_preview(text);
    match kind {
        ToolKind::Execute | ToolKind::Edit => shown,
        _ => as_written(&shown),
    }
}

/// `text` as Markdown that draws as written: a backslash before each
/// character that starts Markdown inside a line (a backslash, code,
/// emphasis, strikethrough or subscript, superscript, a link, HTML, an
/// entity, a table's cell),
/// before one that starts a block at a line's start, after its spaces (a
/// heading, a quote, a list, a rule, an ordered list's `.` or `)`), and
/// before what smart punctuation would change (a quote, a run of 2 `-` or
/// more, a run of 3 `.` or more). The rest (a path's `/`, a lone `.` or
/// `-`) stays as it is, for a client that draws the title as plain text.
fn as_written(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let body = line.trim_start_matches(' ');
        out.push_str(&line[..line.len() - body.len()]);
        let digits = body.len() - body.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let chars: Vec<char> = body.chars().collect();
        let mut i = 0;
        for run in chars.chunk_by(|a, b| a == b) {
            let smart = match run[0] {
                '\'' | '"' => true,
                '-' => run.len() >= 2,
                '.' => run.len() >= 3,
                _ => false,
            };
            for &c in run {
                let starts = i == 0 && matches!(c, '#' | '>' | '-' | '+' | '=');
                let numbered = digits > 0 && i == digits && matches!(c, '.' | ')');
                let inline = matches!(
                    c,
                    '\\' | '`' | '*' | '_' | '~' | '^' | '[' | ']' | '<' | '&' | '|'
                );
                if starts || numbered || inline || smart {
                    out.push('\\');
                }
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// [`title`] as the input has it.
fn said(name: &str, kind: &str, input: &JsonMap) -> String {
    let shown = match kind {
        "file.read" => arg(input, "file_path").map(|p| format!("Read {p}")),
        "file.write" => arg(input, "file_path").map(|p| format!("Write {p}")),
        "file.edit" => arg(input, "file_path").map(|p| format!("Edit {p}")),
        "file.glob" => arg(input, "pattern").map(|p| format!("Find {p}")),
        "text.search" => arg(input, "pattern").map(|p| format!("Search for {p}")),
        "shell.exec" => arg(input, "command").map(str::to_string),
        "web.fetch" => arg(input, "url").map(|u| format!("Fetch {u}")),
        "web.search" => arg(input, "query").map(|q| format!("Search the web for {q}")),
        "task.spawn" => arg(input, "description").map(str::to_string),
        _ => None,
    };
    shown.unwrap_or_else(|| name.to_string())
}

/// `path` against `cwd`: the protocol's paths are absolute.
fn absolute(cwd: &Path, path: &str) -> PathBuf {
    cwd.join(path)
}

/// The files a call touches, for a client that follows along: a file tool's
/// file (at the line a read starts from), a search's directory.
pub(crate) fn locations(kind: &str, input: &JsonMap, cwd: &Path) -> Vec<ToolCallLocation> {
    match kind {
        "file.read" | "file.write" | "file.edit" => {
            let Some(path) = arg(input, "file_path") else {
                return Vec::new();
            };
            let line = (kind == "file.read")
                .then(|| input.get("offset").and_then(Value::as_u64))
                .flatten()
                .and_then(|n| u32::try_from(n).ok());
            let at = ToolCallLocation::new(absolute(cwd, path));
            vec![match line {
                Some(line) => at.line(line),
                None => at,
            }]
        }
        "file.glob" | "text.search" => arg(input, "path")
            .map(|p| vec![ToolCallLocation::new(absolute(cwd, p))])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// What an edit or a write changes, as the protocol's diff: an edit's old
/// and new text (the part it replaces, not the whole file), a write's
/// content. Nothing for any other call.
fn diff(kind: &str, input: &JsonMap, cwd: &Path) -> Option<ToolCallContent> {
    let path = absolute(cwd, arg(input, "file_path")?);
    let text = |key| input.get(key).and_then(Value::as_str).unwrap_or_default();
    match kind {
        "file.edit" => Some(
            Diff::new(path, text("new_string"))
                .old_text(text("old_string"))
                .into(),
        ),
        "file.write" => Some(Diff::new(path, text("content")).into()),
        _ => None,
    }
}

/// Everything the model's call says: its title, kind, input, files and, for
/// an edit, the diff. Its status is the caller's to set.
pub(crate) fn call_fields(call: &ToolCall, kind: &str, cwd: &Path) -> ToolCallUpdateFields {
    let fields = ToolCallUpdateFields::new()
        .title(title(&call.name, kind, &call.input))
        .kind(tool_kind(kind))
        .raw_input(Value::Object(call.input.clone()))
        .locations(locations(kind, &call.input, cwd));
    match diff(kind, &call.input, cwd) {
        Some(diff) => fields.content(vec![diff]),
        None => fields,
    }
}

/// The call as a new entry: [`call_fields`] with `status`.
pub(crate) fn new_call(call: &ToolCall, kind: &str, cwd: &Path, status: ToolCallStatus) -> AcpCall {
    let mut entry = AcpCall::new(call.id.clone(), call.name.clone());
    entry.update(call_fields(call, kind, cwd).status(status));
    entry
}

/// How a call ended. `text` is what the model read; it is the call's
/// content, except for an edit that went through, whose diff stays.
/// `output` is the tool's structured result, `title` the one it gave itself,
/// which replaces the call's and so is [`titled`] as the call's was.
pub(crate) fn result_fields(
    kind: &str,
    is_error: bool,
    text: &str,
    output: Option<&Value>,
    title: Option<&str>,
) -> ToolCallUpdateFields {
    let status = if is_error {
        ToolCallStatus::Failed
    } else {
        ToolCallStatus::Completed
    };
    let mut fields = ToolCallUpdateFields::new().status(status);
    let keeps_diff = !is_error && matches!(kind, "file.edit" | "file.write");
    if !keeps_diff && !text.is_empty() {
        fields = fields.content(vec![ToolCallContent::from(text.to_string())]);
    }
    if let Some(output) = output {
        fields = fields.raw_output(output.clone());
    }
    if let Some(title) = title {
        fields = fields.title(titled(title, tool_kind(kind)));
    }
    fields
}

/// The task list as the protocol's plan: every task, in order, with its
/// status. The board's status words are the stream's, read as the stream's
/// reader reads them.
pub(crate) fn plan(tasks: &[Task]) -> Plan {
    plan_of(
        tasks
            .iter()
            .map(|t| (t.subject.as_str(), TaskState::from_word(t.status.as_str()))),
    )
}

/// The task list as the stream's `tasks` frame carries it, as the plan the
/// client shows: the same entries [`plan`] makes of the board's.
pub(crate) fn stream_plan(tasks: &[TaskInfo]) -> Plan {
    plan_of(tasks.iter().map(|t| (t.subject.as_str(), t.status.clone())))
}

/// One plan entry per task, in order. A state the protocol has no status for
/// (a newer haest's `cancelled`) claims no work done (pending), and the
/// entry's text says its word, so the client never shows the task as a
/// plain to-do. The text is the model's words (a session file's, loaded),
/// so it is [`approval_preview`], as a call's title is.
fn plan_of<'t>(tasks: impl Iterator<Item = (&'t str, TaskState)>) -> Plan {
    let entry = |(subject, state): (&str, TaskState)| {
        let (text, status): (Cow<'_, str>, _) = match state {
            TaskState::Pending => (subject.into(), PlanEntryStatus::Pending),
            TaskState::InProgress => (subject.into(), PlanEntryStatus::InProgress),
            TaskState::Completed => (subject.into(), PlanEntryStatus::Completed),
            newer => (
                format!("{subject} ({newer})").into(),
                PlanEntryStatus::Pending,
            ),
        };
        PlanEntry::new(approval_preview(&text), PlanEntryPriority::Medium, status)
    };
    Plan::new(tasks.map(entry).collect())
}

/// How a turn that did not fail ended, in the protocol's words; None for
/// [`StopReason::Error`], which the prompt's answer reports as an error.
pub(crate) fn stop_reason(reason: StopReason, limit: Option<&Limit>) -> Option<AcpStop> {
    Some(match reason {
        StopReason::Error => return None,
        StopReason::MaxTokens if matches!(limit, Some(Limit::TurnSteps(_))) => {
            AcpStop::MaxTurnRequests
        }
        StopReason::MaxTokens => AcpStop::MaxTokens,
        StopReason::Refusal => AcpStop::Refusal,
        StopReason::Aborted => AcpStop::Cancelled,
        // A plain finish (StopReason::EndTurn) and any reason newer than
        // this crate: the turn is over.
        _ => AcpStop::EndTurn,
    })
}

/// A turn that failed ([`StopReason::Error`]) as the prompt's error: what
/// went wrong, and the sort of failure in its data when the loop named one
/// (`{"errorKind": "payment_required"}`), so a client can tell a spent key
/// from an error worth a retry. What went wrong is often a provider's error
/// body, so it is [`approval_preview`], as every notice the editor is told
/// is.
pub(crate) fn turn_failed(end: TurnOutcome) -> Error {
    let why = (end.error.as_deref()).map_or_else(|| "the turn failed".to_owned(), approval_preview);
    let kind = (end.error_kind).map(|kind| json!({"errorKind": kind.as_str()}));
    Error::new(ErrorCode::INTERNAL_ERROR, why).data(kind)
}

#[cfg(test)]
pub(crate) mod tests;
