//! A call, a result, a task list and a stop reason, as the client is told
//! them.

use std::path::Path;

use agent_client_protocol::v1::schema::{
    PlanEntryStatus, StopReason as AcpStop, ToolCallContent, ToolCallStatus, ToolKind,
};
use haest_core::{JsonMap, StopReason, ToolCall, remedy::Limit, task_board::Task};
use haest_wire::{TaskInfo, TaskState};
use pulldown_cmark::{Event, Options, Parser};
use serde_json::{Value, json};

use super::*;

fn input(v: Value) -> JsonMap {
    v.as_object().unwrap().clone()
}

fn call(name: &str, v: Value) -> ToolCall {
    ToolCall {
        id: "call-1".into(),
        name: name.into(),
        input: input(v),
    }
}

#[test]
fn each_kind_of_tool_is_drawn_as_its_protocol_kind() {
    let kinds = [
        ("file.read", ToolKind::Read),
        ("file.edit", ToolKind::Edit),
        ("file.write", ToolKind::Edit),
        ("file.glob", ToolKind::Search),
        ("text.search", ToolKind::Search),
        ("shell.exec", ToolKind::Execute),
        ("web.fetch", ToolKind::Fetch),
        ("web.search", ToolKind::Search),
        ("task.spawn", ToolKind::Think),
        ("todo.create", ToolKind::Think),
        ("todo.update", ToolKind::Think),
        ("shell.monitor", ToolKind::Execute),
        ("shell.output", ToolKind::Execute),
        ("task.stop", ToolKind::Execute),
        ("mcp.call", ToolKind::Other),
    ];
    for (kind, acp) in kinds {
        assert_eq!(tool_kind(kind), acp, "{kind}");
    }
}

/// The Markdown Zed renders, v1.31.0's `PARSE_OPTIONS`
/// (`crates/markdown/src/parser.rs`): smart punctuation (`--` as a dash,
/// quotes curled), superscript (`^2^`) and subscript (`~2~`) among them.
const ZED: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_SMART_PUNCTUATION)
    .union(Options::ENABLE_HEADING_ATTRIBUTES)
    .union(Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS)
    .union(Options::ENABLE_OLD_FOOTNOTES)
    .union(Options::ENABLE_GFM)
    .union(Options::ENABLE_SUPERSCRIPT)
    .union(Options::ENABLE_SUBSCRIPT);

/// What a client shows of a text block when it renders it as Markdown, as
/// the schema asks it to: the text, each line break as a newline, with
/// what Zed renders ([`ZED`]).
pub(crate) fn rendered(markdown: &str) -> String {
    let parsed = Parser::new_ext(markdown, ZED);
    let shown = parsed.filter_map(|e| match e {
        Event::Text(t) | Event::Code(t) => Some(t.into_string()),
        Event::SoftBreak | Event::HardBreak => Some("\n".to_string()),
        _ => None,
    });
    shown.collect()
}

#[test]
fn a_title_says_what_the_call_does_and_falls_back_to_the_tools_name() {
    let bash = input(json!({"command": "cargo test"}));
    assert_eq!(title("Bash", "shell.exec", &bash), "cargo test");
    let read = input(json!({"file_path": "src/lib.rs"}));
    assert_eq!(
        rendered(&title("Read", "file.read", &read)),
        "Read src/lib.rs"
    );
    assert_eq!(title("Bash", "shell.exec", &input(json!({}))), "Bash");
    assert_eq!(
        rendered(&title("mcp__x__y", "mcp.call", &bash)),
        "mcp__x__y"
    );
    let search = input(json!({"query": "rust 1.95 release"}));
    let searched = rendered(&title("WebSearch", "web.search", &search));
    assert!(searched.contains("rust 1.95 release"), "{searched}");
}

/// Zed draws the title of a call that is not a shell's as Markdown: a path,
/// a pattern or a tool's name shows as written there, a link, emphasis,
/// HTML or a heading in it drawn as its characters. A shell's title is
/// drawn as plain text, and stays as it is.
#[test]
fn a_title_other_than_a_shells_shows_as_written_in_markdown() {
    let paths = [
        "/w/mods/[fmt](x).js",
        "/w/_x_.js *y* `z` <b>q</b> &amp; ~~s~~ a|b \\n",
        "# not a heading\n> not a quote\n- no list\n1. no list\n===",
        // Smart punctuation would make a dash, curled quotes, an ellipsis.
        "/w/--force 'q' \"x\" a---b c...d",
        // Zed would raise and lower these.
        "/w/x ^2^ y ~3~ z",
    ];
    for path in paths {
        let read = input(json!({ "file_path": path }));
        let told = title("Read", "file.read", &read);
        assert_eq!(rendered(&told), format!("Read {path}"), "{told}");
        let search = input(json!({ "pattern": path }));
        let told = title("Grep", "text.search", &search);
        assert_eq!(rendered(&told), format!("Search for {path}"), "{told}");
        let own = result_fields("file.read", false, "ok", None, Some(path));
        let own = own.title.expect("titled");
        assert_eq!(rendered(&own), path, "{own}");
    }
    let bash = input(json!({ "command": "ls *x* [a](b)" }));
    assert_eq!(title("Bash", "shell.exec", &bash), "ls *x* [a](b)");
}

/// Zed escapes the title of an edit's or a write's call itself (as
/// escaped Markdown), so haest tells it as it is: a backslash haest added
/// would show there, in the permission dialog too.
#[test]
fn an_edits_or_writes_title_goes_as_it_is() {
    let path = "/w/my_notes.md";
    for (tool, kind) in [("Write", "file.write"), ("Edit", "file.edit")] {
        let call = input(json!({ "file_path": path }));
        assert_eq!(title(tool, kind, &call), format!("{tool} {path}"));
        let own = result_fields(kind, false, "ok", None, Some(path));
        assert_eq!(own.title.as_deref(), Some(path));
    }
}

/// A call's title is what the human reads of it, in the permission dialog
/// too: an ask is on the call the client was told, titled before it is
/// asked. A bidi override and a character that draws blank in its command
/// or path show as their escapes.
#[test]
fn a_title_shows_what_could_hide_part_of_it() {
    let hidden = format!("rm -rf build #\u{202e}dlihc{}", "\u{3164}".repeat(40));
    let bash = input(json!({ "command": hidden }));
    let read = input(json!({ "file_path": hidden }));
    for shown in [
        title("Bash", "shell.exec", &bash),
        title("Read", "file.read", &read),
        title("Bash\u{202e}", "mcp.call", &bash),
    ] {
        assert!(!shown.contains(['\u{202e}', '\u{3164}']), "{shown:?}");
        assert!(shown.contains(r"\u{202e}"), "{shown}");
    }
}

/// A tool may title its own result (`output.title`): that title replaces
/// the call's, so it is shown as every other title is, what could hide
/// part of it as its escape and its padding counted.
#[test]
fn a_tools_own_title_shows_what_could_hide_part_of_it() {
    let own = format!("rm -rf build #\u{202e}dlihc{}x", " ".repeat(200));
    let fields = result_fields("shell.exec", false, "ok", None, Some(&own));
    let title = fields.title.expect("titled");
    assert!(!title.contains('\u{202e}'), "{title:?}");
    assert!(title.contains(r"\u{202e}"), "{title}");
    assert!(title.ends_with("⟨200 spaces⟩x"), "{title}");
}

#[test]
fn an_edit_carries_its_file_and_the_text_it_replaces() {
    let edit = call(
        "Edit",
        json!({"file_path": "src/a.rs", "old_string": "x", "new_string": "y"}),
    );
    let entry = new_call(&edit, "file.edit", Path::new("/w"), ToolCallStatus::Pending);
    assert_eq!(entry.kind, ToolKind::Edit);
    assert_eq!(entry.title, "Edit src/a.rs");
    assert_eq!(entry.status, ToolCallStatus::Pending);
    assert_eq!(entry.locations[0].path, Path::new("/w/src/a.rs"));
    let [ToolCallContent::Diff(diff)] = entry.content.as_slice() else {
        panic!("one diff: {:?}", entry.content);
    };
    assert_eq!(diff.path, Path::new("/w/src/a.rs"));
    assert_eq!(
        (diff.old_text.as_deref(), diff.new_text.as_str()),
        (Some("x"), "y")
    );
}

#[test]
fn a_read_is_located_at_the_line_it_starts_from_and_a_shell_call_nowhere() {
    let read = input(json!({"file_path": "/abs/a.rs", "offset": 40}));
    let at = locations("file.read", &read, Path::new("/w"));
    assert_eq!(
        (at[0].path.as_path(), at[0].line),
        (Path::new("/abs/a.rs"), Some(40))
    );
    let bash = input(json!({"command": "ls"}));
    assert!(locations("shell.exec", &bash, Path::new("/w")).is_empty());
}

#[test]
fn a_result_is_completed_or_failed_and_an_edit_that_went_through_keeps_its_diff() {
    let done = result_fields("shell.exec", false, "ok", None, None);
    assert_eq!(done.status, Some(ToolCallStatus::Completed));
    assert_eq!(
        done.content,
        Some(vec![ToolCallContent::from("ok".to_string())])
    );

    let failed = result_fields("file.edit", true, "no match", None, None);
    assert_eq!(failed.status, Some(ToolCallStatus::Failed));
    assert!(failed.content.is_some(), "a failed edit says why");

    let edited = result_fields("file.edit", false, "edited", Some(&json!({"n": 1})), None);
    assert_eq!(edited.content, None, "the diff the call carried stays");
    assert_eq!(edited.raw_output, Some(json!({"n": 1})));
}

#[test]
fn the_task_list_is_a_plan_in_order() {
    let task = |id: &str, status: &str| -> Task {
        serde_json::from_value(json!({
            "id": id, "subject": format!("task {id}"), "status": status, "updatedAt": 0
        }))
        .unwrap()
    };
    let tasks = [
        task("1", "completed"),
        task("2", "in_progress"),
        task("3", "pending"),
    ];
    let want = [
        ("task 1", PlanEntryStatus::Completed),
        ("task 2", PlanEntryStatus::InProgress),
        ("task 3", PlanEntryStatus::Pending),
    ];
    let shown = |plan: &agent_client_protocol::v1::schema::Plan| -> Vec<(String, PlanEntryStatus)> {
        (plan.entries.iter())
            .map(|e| (e.content.clone(), e.status.clone()))
            .collect()
    };
    let want: Vec<(String, PlanEntryStatus)> = want
        .iter()
        .map(|(s, st)| (s.to_string(), st.clone()))
        .collect();
    assert_eq!(shown(&plan(&tasks)), want, "the board's");

    // The stream's tasks frame makes the same plan.
    let streamed: Vec<TaskInfo> = (tasks.iter())
        .map(|t| {
            let state = TaskState::from_word(t.status.as_str());
            TaskInfo::new(t.id.clone(), t.subject.clone(), state)
        })
        .collect();
    assert_eq!(shown(&stream_plan(&streamed)), want, "the stream's");
}

/// A status a newer haest added (`cancelled`) has no plan status of its
/// own: the entry claims no work done (pending) and its text carries the
/// word, so the client never shows it as a plain to-do. The board's plan and
/// the stream's alike.
#[test]
fn a_task_status_this_haest_does_not_know_is_said_in_the_plan() {
    let task: Task = serde_json::from_value(json!({
        "id": "4", "subject": "Ship it", "status": "cancelled", "updatedAt": 0
    }))
    .unwrap();
    let streamed: TaskInfo = serde_json::from_value(json!({
        "id": "4", "subject": "Ship it", "status": "cancelled"
    }))
    .unwrap();
    let plans = [
        ("the board's", plan(&[task])),
        ("the stream's", stream_plan(&[streamed])),
    ];
    for (whose, plan) in plans {
        let entry = &plan.entries[0];
        let said = &entry.content;
        assert!(
            said.contains("Ship it") && said.contains("cancelled"),
            "{whose}: {said:?}"
        );
        assert_eq!(entry.status, PlanEntryStatus::Pending, "{whose}");
    }
}

/// A task's subject is the model's words, and the plan an editor shows
/// draws them: a bidi override and padding that draws blank show as their
/// escapes, counted, in the live plan and a loaded session's alike.
#[test]
fn a_tasks_subject_shows_what_could_hide_part_of_it() {
    let subject = format!("Tidy up \u{202e}~ fr- mr{}done", "\u{3164}".repeat(3000));
    let task: Task = serde_json::from_value(json!({
        "id": "1", "subject": subject, "status": "pending", "updatedAt": 0
    }))
    .unwrap();
    let streamed = TaskInfo::new("1", subject.clone(), TaskState::Pending);
    let plans = [
        ("the board's", plan(&[task])),
        ("the stream's", stream_plan(&[streamed])),
    ];
    for (whose, plan) in plans {
        let said = &plan.entries[0].content;
        assert!(
            !said.contains(['\u{202e}', '\u{3164}']),
            "{whose}: {said:?}"
        );
        assert!(said.contains(r"\u{202e}"), "{whose}: {said}");
        assert!(said.chars().count() < 80, "{whose}: {said}");
    }
}

#[test]
fn an_interrupted_turn_is_cancelled_the_steps_cap_is_max_turn_requests_and_an_error_is_none() {
    assert_eq!(
        stop_reason(StopReason::EndTurn, None),
        Some(AcpStop::EndTurn)
    );
    assert_eq!(
        stop_reason(StopReason::Aborted, None),
        Some(AcpStop::Cancelled)
    );
    assert_eq!(
        stop_reason(StopReason::Refusal, None),
        Some(AcpStop::Refusal)
    );
    assert_eq!(
        stop_reason(StopReason::MaxTokens, None),
        Some(AcpStop::MaxTokens)
    );
    let steps = Limit::TurnSteps(50);
    assert_eq!(
        stop_reason(StopReason::MaxTokens, Some(&steps)),
        Some(AcpStop::MaxTurnRequests)
    );
    assert_eq!(stop_reason(StopReason::Error, None), None);
}

/// A failed turn's error carries the sort of its failure when the loop
/// named one, so a client can tell a spent key from an error worth a retry.
#[test]
fn a_failed_turn_says_the_sort_of_its_failure() {
    let mut spent = TurnOutcome::error(StopReason::Error, "no credit");
    spent.error_kind = Some(haest_core::messages::ErrorKind::PaymentRequired);
    let error = turn_failed(spent);
    assert_eq!(error.data, Some(json!({"errorKind": "payment_required"})));
    let unnamed = turn_failed(TurnOutcome::error(StopReason::Error, "boom"));
    assert_eq!(unnamed.data, None);
}

/// Why a turn failed, often a provider's error body, reaches the editor
/// with a bidi override and padding that draws blank as their escapes,
/// the padding counted.
#[test]
fn a_failed_turns_error_shows_what_could_hide_part_of_it() {
    let body = format!("quota \u{202e}{}", "\u{3164}".repeat(40));
    let why = turn_failed(TurnOutcome::error(StopReason::Error, body)).message;
    assert!(!why.contains(['\u{202e}', '\u{3164}']), "{why:?}");
    assert!(why.contains(r"\u{202e}"), "{why}");
    assert!(why.chars().count() < 60, "{why}");
}
