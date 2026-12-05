//! The editor's permission dialog: what the human reads of the call an
//! ask holds up.

use std::path::Path;

use agent_client_protocol::v1::schema::{ClientCapabilities, SubagentCapabilities};
use serde_json::json;

use super::{support::first_user, *};

/// initialize, session/new and one prompt saying `ask`: what the client
/// was told by the time the prompt answered.
async fn one_prompt(
    cx: &ConnectionTo<agent_client_protocol::Agent>,
    told: &mut Told,
    cwd: &Path,
    ask: &str,
) -> Result<Vec<Seen>, Error> {
    cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
        .block_task()
        .await?;
    let sid = cx
        .send_request(NewSessionRequest::new(cwd))
        .block_task()
        .await?
        .session_id;
    cx.send_request(PromptRequest::new(sid, text(ask)))
        .block_task()
        .await?;
    Ok(told.drain())
}

/// The permission requests in `seen`, each with where it is.
fn asks(seen: &[Seen]) -> Vec<(usize, &Value)> {
    let asked = seen.iter().enumerate().filter_map(|(at, s)| match s {
        Seen::Asked(a) => Some((at, a)),
        Seen::Update(..) => None,
    });
    asked.collect()
}

/// The editor's permission dialog hides nothing of the command the human
/// allows: the call the ask is on, titled with its command before it is
/// asked, shows a bidi override and a character that draws blank as their
/// escapes.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_in_the_permission_dialog_hides_nothing() {
    let home = Home::new("acp-hidden");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let command = format!("rm -rf build #\u{202e}dlihc{}", "\u{3164}".repeat(40));
    let model = FakeModel::new([bash(&command), Reply::Text("cleaned up".into())]);
    home.serve(&model);

    with_haest(&home, BASH, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, "clean up").await?;
        let asked = asks(&seen).first().map(|(at, _)| *at);
        let asked = asked.unwrap_or_else(|| panic!("no permission asked: {seen:#?}"));
        // What the client holds of the call when the dialog opens.
        let titles: Vec<&str> = updates(&seen[..asked], "tool_call_update")
            .iter()
            .filter_map(|u| u["title"].as_str())
            .collect();
        assert!(!titles.is_empty(), "never titled: {seen:#?}");
        for title in titles {
            assert!(!title.contains(['\u{202e}', '\u{3164}']), "{title:?}");
            assert!(title.contains(r"\u{202e}dlihc\u{3164}"), "{title}");
        }
        Ok(())
    })
    .await;
}

/// A mod that asks before every write, on the call it holds up.
const WRITE_GATE: &str = "export default function (haest) {
  haest.on('tool.before', async (call, ctx) => {
    if (call.name !== 'Write') return
    const req = { toolName: call.name, description: 'the gate asks before a write', inputPreview: String(call.input.file_path), toolUseId: ctx.toolCallId }
    return (await haest.ask(req, ctx.signal)) === 'allow' ? undefined : { deny: 'the gate said no' }
  })
}
";

/// An ask on a write leaves the human what they judge it by: the dialog
/// holds the call's diff, and beside it why the ask was made. The ask is
/// on a call the client already holds, and the protocol's update replaces
/// that call's whole content.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_on_a_write_keeps_the_diff_in_the_permission_dialog() {
    let home = Home::new("acp-write-ask");
    let mods = home.0.join(".config/haest/mods");
    std::fs::create_dir_all(&mods).unwrap();
    std::fs::write(mods.join("gate.js"), WRITE_GATE).unwrap();
    let input = json!({"file_path": "notes.txt", "content": "the new notes"});
    let write = Reply::Tool("Write".into(), input);
    let model = FakeModel::new([write, Reply::Text("written".into())]);
    home.serve(&model);

    let flags = ["--tools", "write", "--mods"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, "write the notes").await?;
        let asked = asks(&seen);
        let [(_, ask)] = asked[..] else {
            panic!("not one permission asked: {seen:#?}");
        };
        let content = ask["toolCall"]["content"].as_array();
        let content = content.unwrap_or_else(|| panic!("no content: {ask:#}"));
        let diff = content.iter().find(|c| c["type"] == "diff");
        let diff = diff.unwrap_or_else(|| panic!("no diff in the dialog: {ask:#}"));
        assert_eq!(diff["newText"], "the new notes", "{ask:#}");
        assert!(
            diff["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("notes.txt"))
        );
        let why = content.iter().filter_map(|c| c["content"]["text"].as_str());
        let why: String = why.collect();
        assert!(why.contains("the gate asks"), "not why it asks: {ask:#}");
        // Once it ran, the call shows its diff alone: the ask is over.
        let last = last_content(&seen, "call-1");
        let last = last.unwrap_or_else(|| panic!("no content: {seen:#?}"));
        assert!(matches!(&last[..], [d] if d["type"] == "diff"), "{last:#?}");
        Ok(())
    })
    .await;
    let notes = std::fs::read_to_string(home.0.join("w/notes.txt")).unwrap();
    assert_eq!(notes, "the new notes", "the allowed write ran");
}

/// A model whose main agent hands `SUBTASK` to a subagent (call
/// `call-main`), and whose subagent runs `rm -rf build` (call `call-sub`),
/// which asks.
fn a_subagent_that_deletes() -> FakeModel {
    let (mut main_calls, mut sub_calls) = (0, 0);
    FakeModel::routed(move |body| {
        let (n, first, last) = if first_user(body).contains("SUBTASK") {
            sub_calls += 1;
            let rm = json!({"command": "rm -rf build", "description": "clean"});
            (sub_calls, ("call-sub", "Bash", rm), "sub done")
        } else {
            main_calls += 1;
            let task = json!({"description": "sub", "prompt": "SUBTASK: clean up"});
            (main_calls, ("call-main", "Agent", task), "all done")
        };
        Some(match n {
            1 => Reply::ToolWithId(first.0.into(), first.1.into(), first.2),
            _ => Reply::Text(last.into()),
        })
    })
}

/// For a client that takes subagents, a subagent's calls go out on its own
/// child session, and so does an ask on one: the client finds the call the
/// ask is on in the session the ask names.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_on_a_subagents_call_goes_out_on_the_subagents_session() {
    let home = Home::new("acp-sub-ask");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = a_subagent_that_deletes();
    home.serve(&model);

    let flags = ["--tools", "bash", "--agents"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let caps = ClientCapabilities::new().subagents(SubagentCapabilities::new());
        let init = InitializeRequest::new(ProtocolVersion::V1).client_capabilities(caps);
        cx.send_request(init).block_task().await?;
        let new = NewSessionRequest::new(&cwd);
        let sid = cx.send_request(new).block_task().await?.session_id;
        let prompt = PromptRequest::new(sid.clone(), text("clean up"));
        cx.send_request(prompt).block_task().await?;
        let seen = told.drain();
        let asked = asks(&seen);
        let ask = asked
            .iter()
            .find(|(_, a)| a["toolCall"]["toolCallId"] == "call-sub");
        let &(_, ask) = ask.unwrap_or_else(|| panic!("the call never asked: {seen:#?}"));
        let owner = seen.iter().find_map(|s| match s {
            Seen::Update(u, session) if u["toolCallId"] == "call-sub" => Some(session),
            _ => None,
        });
        let owner = owner.unwrap_or_else(|| panic!("the call was never told: {seen:#?}"));
        assert_ne!(
            owner.as_str(),
            &*sid.0,
            "a subagent's call is on its session"
        );
        assert_eq!(ask["sessionId"], owner.as_str(), "{ask:#}");
        Ok(())
    })
    .await;
    assert!(!home.0.join("w/build").exists(), "the allowed command ran");
}

/// The content the client last got for call `id`, from whatever carried
/// it (the call, an update of it, an ask on it): each replaces the last.
fn last_content<'a>(seen: &'a [Seen], id: &str) -> Option<&'a Vec<Value>> {
    seen.iter().rev().find_map(|s| {
        let call = match s {
            Seen::Update(u, _) => u,
            Seen::Asked(a) => &a["toolCall"],
        };
        let content = call["content"].as_array();
        content.filter(|_| call["toolCallId"] == id)
    })
}

/// An ask to load a mod file the agent made names the file the human lets
/// run: the client was told of no call it holds up, so it is shown on a
/// call of its own, titled with the file's path and located at the file,
/// and the file's content is in the dialog. Once allowed, that call is
/// told it completed.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_to_load_a_mod_file_names_the_file_in_the_permission_dialog() {
    let home = Home::new("acp-mod-ask");
    let mods = home.0.join(".config/haest/mods");
    std::fs::create_dir_all(&mods).unwrap();
    let file = mods.join("fresh.js");
    let command = format!(
        "echo 'export default function () {{}} // the fresh mod' > '{}'",
        file.display()
    );
    let model = FakeModel::new([bash(&command), Reply::Text("made a mod".into())]);
    home.serve(&model);

    let flags = ["--tools", "bash", "--mods", "--mod-reload", "ask"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, "make a mod").await?;
        // The model's own call is call-1; the load's ask is on another.
        let asked = asks(&seen);
        let load = asked
            .iter()
            .find(|(_, a)| a["toolCall"]["toolCallId"] != "call-1");
        let &(at, ask) = load.unwrap_or_else(|| panic!("no load asked: {seen:#?}"));
        let id = &ask["toolCall"]["toolCallId"];
        let made = updates(&seen[..at], "tool_call");
        let made = made.iter().find(|c| c["toolCallId"] == *id);
        let made = made.unwrap_or_else(|| panic!("the client never got {id}: {seen:#?}"));
        let title = made["title"].as_str().unwrap_or_default();
        assert!(title.ends_with("fresh.js"), "the file not named: {title:?}");
        assert!(!title.contains("the fresh mod"), "{title:?}");
        let content = ask["toolCall"]["content"].to_string();
        assert!(content.contains("the fresh mod"), "no content: {ask:#}");
        let at_file = made["locations"][0]["path"].as_str().unwrap_or_default();
        let located = Path::new(at_file).is_absolute() && at_file.ends_with("fresh.js");
        assert!(located, "not located at the file: {made:#}");
        let ended = updates(&seen[at..], "tool_call_update");
        let ended = ended.iter().find(|u| u["toolCallId"] == *id);
        let ended = ended.unwrap_or_else(|| panic!("{id} never told it ended: {seen:#?}"));
        assert_eq!(ended["status"], "completed", "allowed: {ended:#}");
        Ok(())
    })
    .await;
    assert!(file.exists());
}
