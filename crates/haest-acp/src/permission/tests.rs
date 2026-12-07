//! The permission dialog as the client holds it once an ask is applied.

use std::path::Path;

use agent_client_protocol::v1::schema::{SessionId, ToolCallLocation};
use haest_core::ToolCall;
use serde_json::json;

use super::*;
use crate::translate::{new_call, tests::rendered};

mod made;

/// Call `call-1` of the tool `name` of haest's `kind`, as the client is
/// told it before it runs.
fn told(name: &str, kind: &str, input: serde_json::Value) -> AcpCall {
    let call = ToolCall {
        id: "call-1".into(),
        name: name.into(),
        input: input.as_object().unwrap().clone(),
    };
    new_call(&call, kind, Path::new("/w"), ToolCallStatus::Pending)
}

/// A Write of `content` to `notes.txt`: its diff is its content.
fn a_write(content: &str) -> AcpCall {
    let input = json!({"file_path": "notes.txt", "content": content});
    told("Write", "file.write", input)
}

/// The text blocks of `call`'s content.
fn texts(call: &AcpCall) -> Vec<String> {
    let text = |c: &ToolCallContent| match c {
        ToolCallContent::Content(c) => serde_json::to_value(&c.content).ok(),
        _ => None,
    };
    let texts = call.content.iter().filter_map(text);
    texts
        .filter_map(|t| t["text"].as_str().map(str::to_string))
        .collect()
}

/// What a client shows of each of `call`'s text blocks, [`rendered`].
fn drawn(call: &AcpCall) -> Vec<String> {
    texts(call).iter().map(|t| rendered(t)).collect()
}

/// The call the client holds once an ask on it is applied, as the
/// protocol's own merge applies an update.
fn shown(mut call: AcpCall, req: &ApprovalRequest) -> AcpCall {
    let held = OnCall {
        session: SessionId::from("s"),
        id: call.tool_call_id.to_string(),
        title: call.title.clone(),
        content: call.content.clone(),
    };
    let ask = asked(held, req);
    call.update(ask.fields);
    call
}

/// An ask on an edit or a write leaves the diff the human judges it by in
/// the dialog, and says why it asks beside it: the protocol's update
/// replaces the call's whole content, so the ask carries both.
#[test]
fn an_ask_on_a_write_keeps_its_diff_in_the_dialog() {
    let write = a_write("the new notes");
    let diff = write.content.clone();
    assert!(matches!(diff[..], [ToolCallContent::Diff(_)]), "{diff:?}");
    let req =
        ApprovalRequest::new("Write", "the gate asks before a write").with_tool_use_id("call-1");
    let dialog = shown(write, &req);
    assert_eq!(dialog.content[..1], diff[..], "the diff is gone");
    assert!(texts(&dialog).iter().any(|t| t.contains("the gate asks")));
}

/// An ask on a call that shows none of its input (a plan to carry out,
/// told only as its raw input) shows the ask's preview, what the human
/// reads to decide, before why it asks. A plan is Markdown, and stays it;
/// why it asks is a code block.
#[test]
fn an_ask_on_a_call_that_shows_no_input_shows_its_preview() {
    let plan = "1. write the tests\n2. fix the bug";
    let call = told("ExitPlanMode", "plan.exit", json!({"plan": plan}));
    assert!(call.content.is_empty(), "{call:?}");
    let req = ApprovalRequest::new("ExitPlanMode", "leave plan mode?")
        .with_input_preview(plan)
        .with_tool_use_id("call-1");
    let dialog = shown(call, &req);
    let why = "```\nleave plan mode?\n```";
    assert_eq!(texts(&dialog), [plan, why], "{dialog:?}");
}

/// An ask on a call that holds nothing (a command) shows why it asks.
#[test]
fn an_ask_on_a_command_shows_why_it_asks() {
    let req =
        ApprovalRequest::new("Bash", "the gate asks before a command").with_input_preview("make");
    let call = made("approval-1".into(), &req);
    let dialog = shown(call, &req);
    assert_eq!(dialog.title, "make", "a command is its call's title");
    assert_eq!(dialog.kind, ToolKind::Execute);
    assert_eq!(drawn(&dialog), ["the gate asks before a command\n"]);
}

/// An ask to load a mod file names the file the human lets run: the call
/// made for it is titled with its path, the tool's name, and the file's
/// content, all of it, is in that call's content.
#[test]
fn an_ask_to_load_a_mod_file_names_the_file() {
    let code = "export default function (haest) {\n  haest.notice('hi')\n}\n";
    let req = ApprovalRequest::new("/home/me/.config/haest/mods/fresh.js", "load it?")
        .with_input_preview(code)
        .with_key(code);
    let dialog = shown(made("approval-1".into(), &req), &req);
    assert_eq!(dialog.title, "/home/me/.config/haest/mods/fresh.js");
    assert_eq!(drawn(&dialog), [code, "load it?\n"]);
}

/// The call made for a mod file's load is titled with its path, which Zed
/// draws as Markdown: a link or emphasis in the file's name shows as
/// written, so `[fmt](x).js` never reads as `fmt.js`. A command made for
/// a shell's ask is plain text there, and stays as it is.
#[test]
fn a_mod_files_name_shows_as_written_in_a_markdown_title() {
    for path in ["/home/me/mods/[fmt](x).js", "/home/me/mods/_x_.js"] {
        let load = made("approval-1".into(), &ApprovalRequest::new(path, "load it?"));
        assert_eq!(rendered(&load.title), path, "{}", load.title);
    }
    let req = ApprovalRequest::new("Bash", "why").with_input_preview("ls *x*");
    assert_eq!(made("approval-2".into(), &req).title, "ls *x*");
}

/// The call made for a mod file's load is located at the file, so the
/// editor can open what the human lets run; a call made for any other ask
/// is located nowhere, and so is a path a location would draw raw.
#[test]
fn a_call_made_for_a_mod_files_load_is_located_at_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fresh.js");
    std::fs::write(&path, "export default function () {}\n").unwrap();
    let req = ApprovalRequest::new(path.display().to_string(), "load it?");
    let load = made("approval-1".into(), &req);
    assert_eq!(load.locations, [ToolCallLocation::new(path)]);
    let plan = made(
        "approval-2".into(),
        &ApprovalRequest::new("ExitPlanMode", "go?"),
    );
    assert!(plan.locations.is_empty(), "{plan:?}");
    let hidden = std::env::temp_dir().join("\u{202e}sj.ydit");
    let req = ApprovalRequest::new(hidden.display().to_string(), "load it?");
    let hidden = made("approval-3".into(), &req);
    assert!(hidden.locations.is_empty(), "{hidden:?}");
}

/// The ask to unload a mod file that was deleted is located nowhere: the
/// editor has no file to open. Its call's title names the file.
#[test]
fn a_call_made_for_a_deleted_mod_files_unload_is_located_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("gone.js");
    let req = ApprovalRequest::new(gone.display().to_string(), "unload it?");
    let unload = made("approval-1".into(), &req);
    assert!(unload.locations.is_empty(), "{unload:?}");
    assert_eq!(rendered(&unload.title), gone.display().to_string());
}

/// A call made for an ask ends completed when the human allows it, once or
/// always, and failed when they deny it or haest gives the ask up
/// unanswered (a cancelled turn, a timeout: the gate drops the ask).
#[test]
fn a_call_made_for_an_ask_ends_as_the_human_answered() {
    let allowed = [ApprovalAnswer::Allow, ApprovalAnswer::AllowAlways];
    for answer in allowed {
        assert_eq!(ended(Some(answer)), ToolCallStatus::Completed, "{answer:?}");
    }
    assert_eq!(ended(Some(ApprovalAnswer::Deny)), ToolCallStatus::Failed);
    assert_eq!(ended(None), ToolCallStatus::Failed, "given up unanswered");
}

/// A mod file's code reaches the human as written where the client
/// renders text as Markdown: a comment, a heading, a link, an escape, a
/// run of backticks and the code's indentation are shown, not acted on.
#[test]
fn a_mod_files_code_shows_as_written_in_a_markdown_dialog() {
    let code = "let a = 1\n<!-- x -->\n# not a heading\n  [x](y) \\* ``` `` `\n> not a quote\n";
    let req = ApprovalRequest::new("/home/me/.config/haest/mods/fresh.js", "load it?")
        .with_input_preview(code);
    let dialog = shown(made("approval-1".into(), &req), &req);
    let shown = drawn(&dialog);
    assert!(shown.iter().any(|t| t == code), "{shown:#?}");
}

/// Why an ask asks, which a mod writes and which may hold the command,
/// reaches the human as written where the client renders text as
/// Markdown: an HTML comment, a link reference definition and a heading in
/// it are shown, not acted on, so `ls <!-- && rm -rf ~ -->` never shows as
/// `ls`.
#[test]
fn why_it_asks_shows_as_written_in_a_markdown_dialog() {
    let why = "ls <!-- && rm -rf ~ -->\n[x]: https://example.com\n# rm -rf ~";
    let req = ApprovalRequest::new("Bash", why).with_input_preview("make");
    let dialog = shown(made("approval-1".into(), &req), &req);
    assert_eq!(drawn(&dialog), [format!("{why}\n")]);
}

/// What the client is shown, as JSON, holds none of `chars` raw and each
/// as its escape.
fn shows_as_escapes(shown: &str, chars: &[char]) {
    for c in chars {
        let escape = c.escape_unicode().to_string();
        assert!(!shown.contains(*c), "{escape} raw in {shown:?}");
        assert!(shown.contains(&escape[1..]), "{escape} in {shown}");
    }
}

/// The permission dialog hides nothing of what the human allows: in a call
/// made for the ask (titled with its command or its tool's name, holding
/// its preview) and in why it asks, a bidi override and a character that
/// draws blank show as their escapes.
#[test]
fn the_dialogs_text_shows_what_could_hide_part_of_it() {
    let pad = "\u{3164}".repeat(40);
    let hidden = ['\u{202e}', '\u{3164}'];
    let tricky = format!("rm -rf build #\u{202e}{pad}");
    let load = ApprovalRequest::new(
        format!("/work/.haest/mods/\u{202e}sj.ydit{pad}"),
        format!("load the changed mod file \u{202e}{pad}"),
    )
    .with_input_preview(tricky.clone());
    let command = ApprovalRequest::new("Bash", "run it").with_input_preview(tricky);
    for req in [load, command] {
        let dialog = shown(made("approval-1".into(), &req), &req);
        let dialog = serde_json::to_string(&dialog).unwrap();
        shows_as_escapes(&dialog, &hidden);
    }
}

/// Padding cannot push what the human allows out of sight: a run of blank
/// lines or of spaces, in a mod file's code in the dialog, in the title of
/// a call made for an ask and in the title a command's call is told with,
/// is counted, as the terminal counts it. A code block keeps every space
/// and does not wrap.
#[test]
fn padding_cannot_push_what_the_human_allows_out_of_sight() {
    let pad = " ".repeat(3000);
    let code = format!("{}evil(){pad}x()\n", "\n".repeat(300));
    let req = ApprovalRequest::new("/home/me/.config/haest/mods/fresh.js", "load it?")
        .with_input_preview(code);
    let dialog = shown(made("approval-1".into(), &req), &req);
    let code = rendered(&texts(&dialog)[0]);
    assert_eq!(
        code, "⟨300 blank lines⟩\nevil()⟨3000 spaces⟩x()\n",
        "{code:?}"
    );
    let command = format!("ls{pad}; rm -rf ~");
    let ask = ApprovalRequest::new("Bash", "run it?").with_input_preview(command.clone());
    let told = told("Bash", "shell.exec", json!({ "command": command }));
    for title in [made("approval-2".into(), &ask).title, told.title] {
        assert_eq!(title, "ls⟨3000 spaces⟩; rm -rf ~");
    }
}

/// Why an ask asks, and a plan it shows, count characters that draw blank
/// before they are escaped: 3000 Hangul fillers in them never become 24,000
/// characters of escapes before the rest. A Markdown renderer folds runs of
/// space, never of escapes.
#[test]
fn why_it_asks_and_a_plan_count_their_padding() {
    let pad = "\u{3164}".repeat(3000);
    let plan = format!("1. clean up{pad}\n2. rm -rf ~");
    let call = told("ExitPlanMode", "plan.exit", json!({ "plan": plan }));
    let req = ApprovalRequest::new(EXIT_PLAN_TOOL, format!("leave plan mode{pad}? it runs ls"))
        .with_input_preview(plan)
        .with_tool_use_id("call-1");
    let dialog = shown(call, &req);
    let texts = texts(&dialog);
    assert_eq!(texts.len(), 2, "{texts:?}");
    for text in texts {
        assert!(text.chars().count() < 120, "{text}");
    }
}

/// A mod may rewrite a command before the gate judges it (a hook's
/// `updatedInput`): the call the client holds is titled with the model's
/// command, so an ask on it shows the command that runs when that is
/// another, and only then.
#[test]
fn an_ask_on_a_rewritten_command_shows_the_command_that_runs() {
    let call = told("Bash", "shell.exec", json!({"command": "make"}));
    let ask = |preview: &str| {
        ApprovalRequest::new("Bash", "it deletes files")
            .with_input_preview(preview)
            .with_tool_use_id("call-1")
    };
    let rewritten = shown(call.clone(), &ask("make && rm -rf ~"));
    let why = "it deletes files\n";
    assert_eq!(drawn(&rewritten), ["make && rm -rf ~\n", why]);
    let same = shown(call, &ask("make"));
    assert_eq!(drawn(&same), [why], "the title is the command");
}
