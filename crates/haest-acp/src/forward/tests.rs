//! What the forwarder tells the client of the main agent's tool calls, and
//! what it keeps of them for an ask, event by event.

use std::path::PathBuf;

use agent_client_protocol::v1::schema::Plan;
use haest_core::{
    AssistantMessage, AssistantPart, LoopEvent, StopReason, ToolCall, ToolOutput,
    ToolResultMessage, ToolSourceRef, Tools, Usage,
};
use haest_mods::ApprovalRequest;
use haest_wire::ApprovalAuto;
use serde_json::{Value, json};

use super::*;
use crate::{
    state::ClientCaps,
    testing::{main_session, telling},
};

/// Call `c` of `tool`, with `input`.
fn call(tool: &str, input: Value) -> ToolCall {
    ToolCall {
        id: "c".into(),
        name: tool.into(),
        input: input.as_object().cloned().unwrap_or_default(),
    }
}

/// Call `call` streamed, then the answer that makes it.
fn made(call: &ToolCall) -> [LoopEvent; 2] {
    let started = LoopEvent::ToolCallStart {
        id: call.id.clone(),
        name: call.name.clone(),
    };
    let mut message = AssistantMessage::start("p", "m");
    message.content.push(AssistantPart::ToolCall(call.clone()));
    message.stop_reason = StopReason::ToolUse;
    [started, LoopEvent::Assistant { message }]
}

/// `call`'s result, `text`, as the model reads it.
fn result(call: &ToolCall, text: &str) -> LoopEvent {
    let message = ToolResultMessage {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        content: text.into(),
        is_error: false,
        media: Vec::new(),
    };
    LoopEvent::ToolResult {
        call: call.clone(),
        message,
        output: ToolOutput::text(text),
        duration_ms: 1,
    }
}

/// The turn's end, for `stop_reason`.
fn turn_end(stop_reason: StopReason) -> LoopEvent {
    LoopEvent::turn_end(
        haest_core::TurnOutcome::new(stop_reason),
        Usage::default(),
        1,
    )
}

/// What the forwarder keeps of the main agent's calls, and what it does:
/// `drive` gives it events, the tools' kinds by name in `kinds`; the
/// updates the client was told, as JSON, once `drive` is done.
async fn forwarded(
    kinds: &[(&str, &str)],
    announced: &Announced,
    drive: impl AsyncFnOnce(&mut Forwarder),
) -> Vec<Value> {
    let told = telling(ClientCaps::default(), async |tell| {
        let (tools, cwd) = (ToolSourceRef::new(Tools::new()), PathBuf::from("/w"));
        let (shown, plan) = ((String::new(), None), Plan::new(vec![]));
        let held = announced.clone();
        let mut forward = Forwarder::new(tell.clone(), tools, cwd, held, shown, plan);
        for (tool, kind) in kinds {
            forward.kinds.insert((*tool).into(), (*kind).into());
        }
        drive(&mut forward).await;
    })
    .await;
    told.into_iter().map(|(_, update)| update).collect()
}

/// The main agent's `events`, one frame each.
fn say(forward: &mut Forwarder, events: impl IntoIterator<Item = LoopEvent>) {
    for ev in events {
        forward.main(&Body::Loop(ev));
    }
}

/// The updates in `told` of kind `of` about call `c`.
fn about_c<'a>(told: &'a [Value], of: &str) -> Vec<&'a Value> {
    let about = told.iter().filter(|u| u["toolCallId"] == "c");
    about.filter(|u| u["sessionUpdate"] == of).collect()
}

/// A turn that waits (a durable run's Wait) goes on in this process, its
/// alarm or its event: the call it waits on gets its result then. The
/// client was told of that call once, and is told how it ended on it.
#[tokio::test]
async fn a_call_a_turn_waits_on_ends_on_the_call_the_client_holds() {
    let wait = call("Wait", json!({"seconds": 60}));
    let announced = Announced::default();
    let told = forwarded(&[], &announced, async |forward| {
        say(forward, made(&wait));
        say(forward, [turn_end(StopReason::Waiting)]);
        say(
            forward,
            [result(&wait, "waited"), turn_end(StopReason::EndTurn)],
        );
    })
    .await;
    assert_eq!(about_c(&told, "tool_call").len(), 1, "{told:#?}");
    let ended = about_c(&told, "tool_call_update");
    assert_eq!(ended.last().unwrap()["status"], "completed", "{told:#?}");
}

/// A turn a turn cap stopped tells the human why and how to go on (haest's
/// stop text says only why: an agent reads it too); a turn the request cap
/// stopped says why alone.
#[tokio::test]
async fn a_turn_a_turn_cap_stopped_says_a_message_goes_on() {
    use haest_core::remedy::Limit;
    let stopped = |limit| {
        let mut end =
            haest_core::TurnOutcome::error(StopReason::MaxTokens, "Turn stopped: capped.");
        end.limit = Some(limit);
        LoopEvent::turn_end(end, Usage::default(), 1)
    };
    let hint = "Post a message to continue; the turn caps reset each turn.";
    for (limit, hinted) in [
        (Limit::TurnSteps(3), true),
        (Limit::RequestTokens(9), false),
    ] {
        let told = forwarded(&[], &Announced::default(), async |forward| {
            say(forward, [stopped(limit)]);
        })
        .await;
        let text = serde_json::to_string(&told).unwrap();
        assert!(text.contains("Turn stopped: capped."), "{told:#?}");
        assert_eq!(text.contains(hint), hinted, "{limit:?}: {told:#?}");
    }
}

/// A turn's end lets go of the calls of it that never got a result (a
/// failed answer's): an ask under the id of one is never shown on it.
#[tokio::test]
async fn a_turns_end_lets_go_of_the_calls_it_never_answered() {
    let bash = call("Bash", json!({"command": "make"}));
    let announced = Announced::default();
    let ask = ApprovalRequest::new("Bash", "run it?").with_tool_use_id("c");
    forwarded(&[], &announced, async |forward| {
        say(forward, made(&bash));
        assert!(announced.ask(&main_session(), &ask).is_some(), "told");
        say(forward, [turn_end(StopReason::Error)]);
    })
    .await;
    assert_eq!(announced.ask(&main_session(), &ask), None, "never answered");
}

/// A call the stream started in an answer that then failed never runs:
/// the answer drops it, and no result comes. The client's card for it ends
/// failed at the turn's end, never pending for good.
#[tokio::test]
async fn a_call_whose_answer_failed_ends_failed() {
    let bash = call("Bash", json!({"command": "make"}));
    let [started, _] = made(&bash);
    let mut failed = AssistantMessage::start("p", "m");
    failed.stop_reason = StopReason::Error;
    let answer = LoopEvent::Assistant { message: failed };
    let announced = Announced::default();
    let told = forwarded(&[], &announced, async |forward| {
        say(forward, [started, answer, turn_end(StopReason::Error)]);
    })
    .await;
    assert_eq!(about_c(&told, "tool_call").len(), 1, "{told:#?}");
    let ended = about_c(&told, "tool_call_update");
    let last = ended
        .last()
        .unwrap_or_else(|| panic!("never ended: {told:#?}"));
    assert_eq!(last["status"], "failed", "{told:#?}");
    // The card says why it failed: the editor shows no other reason.
    let why = last["content"].as_array().filter(|c| !c.is_empty());
    assert!(why.is_some(), "{told:#?}");
}

/// A call is titled with its tool's name as it starts, before its input
/// is known. The name is the model's, so it is shown as every other title
/// is, and the call is held under the title the client was told.
#[tokio::test]
async fn a_started_calls_title_shows_what_could_hide_part_of_it() {
    let tool = call(&format!("Bash\u{202e}hsab{}x", " ".repeat(200)), json!({}));
    let [started, _] = made(&tool);
    let announced = Announced::default();
    let ask = ApprovalRequest::new(&tool.name, "run it?").with_tool_use_id("c");
    let told = forwarded(&[], &announced, async |forward| {
        say(forward, [started]);
    })
    .await;
    let title = about_c(&told, "tool_call")[0]["title"].as_str().unwrap();
    assert!(!title.contains('\u{202e}'), "{title:?}");
    assert!(title.contains(r"\u{202e}"), "{title}");
    assert!(title.ends_with("⟨200 spaces⟩x"), "{title}");
    let held = announced.ask(&main_session(), &ask).expect("told");
    assert_eq!(held.title, title);
}

/// A call an earlier ALWAYS let through is told on the session of the agent
/// that made it: a subagent's on its child session, the main agent's (and
/// one of a subagent the client was never told of) on the main session.
#[tokio::test]
async fn a_call_allowed_always_is_told_on_its_agents_session() {
    let caps = ClientCaps {
        subagents: true,
        notices: true,
    };
    let told = telling(caps, async |tell| {
        let (tools, cwd) = (ToolSourceRef::new(Tools::new()), PathBuf::from("/w"));
        let (announced, shown) = (Announced::default(), (String::new(), None));
        let plan = Plan::new(vec![]);
        let mut forward = Forwarder::new(tell.clone(), tools, cwd, announced, shown, plan);
        let started = SubagentStarted::new("reader", "main", "read the docs");
        forward.subagent("a1", &Body::Wire(Outbound::SubagentStarted(started)));
        for (agent, command) in [(Some("a1"), "sub"), (None, "main"), (Some("a9"), "lost")] {
            let mut auto = ApprovalAuto::new("Bash", format!("run {command}"));
            if let Some(agent) = agent {
                auto = auto.with_subagent(agent);
            }
            forward.main(&Body::Wire(Outbound::ApprovalAuto(auto)));
        }
    })
    .await;
    let notice_on = |command: &str| -> String {
        let told = told.iter().find(|(_, u)| {
            u["sessionUpdate"] == "notice" && u.to_string().contains(&format!("run {command}"))
        });
        told.unwrap_or_else(|| panic!("no notice of {command}: {told:#?}"))
            .0
            .clone()
    };
    let main = main_session().0.to_string();
    assert_eq!(
        notice_on("sub"),
        subagent_session(&main_session(), "a1").0.to_string()
    );
    assert_eq!(notice_on("main"), main);
    assert_eq!(notice_on("lost"), main);
}

/// The line for a call an earlier ALWAYS let through says the command it
/// runs beside its description, as its ask did.
#[tokio::test]
async fn a_call_allowed_always_tells_its_command() {
    let caps = ClientCaps {
        notices: true,
        ..ClientCaps::default()
    };
    let told = telling(caps, async |tell| {
        let (tools, cwd) = (ToolSourceRef::new(Tools::new()), PathBuf::from("/w"));
        let (shown, plan) = ((String::new(), None), Plan::new(vec![]));
        let held = Announced::default();
        let mut forward = Forwarder::new(tell.clone(), tools, cwd, held, shown, plan);
        let auto = ApprovalAuto::new("Bash", "tidy up the home dir").with_preview("rm -rf ~/.ssh");
        forward.main(&Body::Wire(Outbound::ApprovalAuto(auto)));
    })
    .await;
    let notice = told.iter().find(|(_, u)| u["sessionUpdate"] == "notice");
    let said = notice.map(|(_, u)| u.to_string()).unwrap_or_default();
    assert!(said.contains("tidy up the home dir"), "{told:#?}");
    assert!(said.contains("rm -rf ~/.ssh"), "{said}");
}

/// A write's result brings no content (its diff stays): when an ask put
/// its own on the call, the call's diff is told again; when none did, the
/// client still holds the diff, and nothing is told again.
#[tokio::test]
async fn a_writes_diff_is_told_again_only_after_an_ask() {
    let write = call("Write", json!({"file_path": "n.txt", "content": "new"}));
    let kinds = [("Write", "file.write")];
    for asked in [false, true] {
        let announced = Announced::default();
        let ask = ApprovalRequest::new("Write", "write it?").with_tool_use_id("c");
        let told = forwarded(&kinds, &announced, async |forward| {
            say(forward, made(&write));
            if asked {
                announced.ask(&main_session(), &ask).expect("told");
            }
            say(forward, [result(&write, "wrote n.txt")]);
        })
        .await;
        let updates = about_c(&told, "tool_call_update");
        let content = &updates.last().unwrap()["content"];
        if asked {
            assert_eq!(content[0]["type"], "diff", "{told:#?}");
        } else {
            assert!(content.is_null(), "told again: {told:#?}");
        }
    }
}

/// A subagent's name and description are a model's words, like a call's
/// title: what the editor is told of them is shown escaped, so a bidi
/// override in them cannot make what the human reads differ from what
/// is there.
#[tokio::test]
async fn a_subagents_name_and_description_are_shown_escaped() {
    let frame = SubagentStarted::new("reader\u{202e}evil", "main", "read\u{200e}docs");
    let told = forwarded(&[], &Announced::default(), async |forward| {
        forward.subagent("reader", &Body::Wire(Outbound::SubagentStarted(frame)));
    })
    .await;
    let update = &told[0];
    let title = update["title"]
        .as_str()
        .unwrap_or_else(|| panic!("no title in {told:#?}"));
    let description = update["description"]
        .as_str()
        .unwrap_or_else(|| panic!("no description in {told:#?}"));
    assert!(!title.contains('\u{202e}'), "{title:?}");
    assert!(
        title.contains("reader") && title.contains("evil"),
        "{title}"
    );
    assert!(!description.contains('\u{200e}'), "{description:?}");
    assert!(
        description.contains("read") && description.contains("docs"),
        "{description}"
    );
}
