//! How a turn ends on its own (T92): a reply with no tool call ends it, and
//! nothing is sent back, except one re-prompt for a reply the human cannot
//! see.

use super::*;
use crate::{
    messages::{AssistantMessage, AssistantPart},
    tool::ToolOutput,
};

/// A reply that ended on its own with `content` and no tool call.
fn reply(content: Vec<AssistantPart>) -> AssistantMessage {
    let mut answer = text_answer("");
    answer.content = content;
    answer
}

/// A reply that says nothing at all.
fn empty_reply() -> AssistantMessage {
    reply(Vec::new())
}

/// The model's thinking only, signed as Anthropic signs it.
fn thinking_only() -> AssistantMessage {
    reply(vec![AssistantPart::Thinking {
        thinking: "the answer is in here".into(),
        signature: Some("sig".into()),
        redacted: None,
    }])
}

fn guards(events: &[LoopEvent]) -> Vec<&str> {
    let texts = events.iter().filter_map(|e| match e {
        LoopEvent::Guard { text } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// A text-only reply ends the turn on that text: no nudge, no second model
/// call, nothing appended after it. A host's tool that happens to be named
/// `EndTurn` changes nothing (T92 D1, D2).
#[tokio::test]
async fn a_text_only_reply_ends_the_turn_with_its_text_and_nothing_is_sent_back() {
    let p = ScriptedProvider::new([text_answer("Here is the answer."), text_answer("unused")]);
    let end_turn = FnTool::arc("EndTurn", true, |_, _| async {
        Ok(ToolOutput::text("complete"))
    });
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            tools: Some(vec![end_turn]),
            ..Default::default()
        },
    );
    let mut events = Vec::new();
    let end = agent.run("question", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 1);
    assert_eq!(guards(&events), Vec::<&str>::new());
    assert_eq!(roles(agent.history()), ["user", "assistant"]);
    assert!(matches!(agent.history().last(),
        Some(Message::Assistant(a)) if a.text() == "Here is the answer."));
}

/// A reply with no tool call and nothing the human can see gets one
/// re-prompt, a user message the human is shown as a notice; a second such
/// reply ends the turn (T92 D3). The host's end hook is asked only then.
#[tokio::test]
async fn an_empty_reply_is_re_prompted_once_and_a_second_one_ends_the_turn() {
    let p = ScriptedProvider::new([empty_reply(), empty_reply(), text_answer("unused")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let host = Arc::new(Asking::default());
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let mut events = Vec::new();
    let end = agent.run("question", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    let requests = p.requests();
    assert_eq!(requests.len(), 2);
    let sent = &requests[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "user"]);
    let Message::User(re_prompt) = &sent[2] else {
        unreachable!("roles checked")
    };
    assert_eq!(guards(&events), [re_prompt.content.as_str()]);
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "user", "assistant"]
    );
    let ends = host.seen.lock().unwrap().clone();
    let ends = ends.iter().filter(|a| matches!(a, Asked::TurnEnd { .. }));
    assert_eq!(ends.count(), 1, "asked once, when the turn ended");
}

/// The re-prompt goes out once per turn, and the reply it asks for ends the
/// turn as any text-only reply does.
#[tokio::test]
async fn each_turn_re_prompts_its_own_empty_reply_once() {
    let p = ScriptedProvider::new([
        empty_reply(),
        text_answer("one"),
        thinking_only(),
        text_answer("two"),
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    for answer in ["one", "two"] {
        let mut events = Vec::new();
        let end = agent.run("question", &mut events).await;
        assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
        assert_eq!(guards(&events).len(), 1);
        assert!(matches!(agent.history().last(),
            Some(Message::Assistant(a)) if a.text() == answer));
    }
    assert_eq!(p.requests().len(), 4);
}

/// What counts as nothing to see is the reply's shape: no tool call, and no
/// text part with anything but white space in it (Claude Code's check). A
/// reply cut off at its token limit, or a refusal, ends as before: a re-prompt
/// would not change why it said nothing.
#[tokio::test]
async fn only_a_finished_reply_without_visible_text_is_re_prompted() {
    let text = |t: &str| AssistantPart::Text { text: t.into() };
    let mut cut_off = empty_reply();
    cut_off.stop_reason = StopReason::MaxTokens;
    let mut refused = empty_reply();
    refused.stop_reason = StopReason::Refusal;
    let cases = [
        ("empty", empty_reply(), true),
        ("thinking only", thinking_only(), true),
        ("an empty text part", reply(vec![text("")]), true),
        ("white space", reply(vec![text(" \n\t")]), true),
        ("text", reply(vec![text(""), text("ok")]), false),
        ("cut off", cut_off, false),
        ("refused", refused, false),
    ];
    for (case, first, re_prompted) in cases {
        let p = ScriptedProvider::new([first, text_answer("after")]);
        let (mut agent, _) = agent_with(&p, Opts::default());
        let mut events = Vec::new();
        let _ = agent.run("question", &mut events).await;
        assert_eq!(p.requests().len(), 1 + usize::from(re_prompted), "{case}");
        assert_eq!(guards(&events).len(), usize::from(re_prompted), "{case}");
    }
}

/// A call of a host tool named `EndTurn` is an ordinary call since T92: it
/// runs, its result lands, and the turn goes on until a reply with no call
/// ends it. (An old session's EndTurn calls resume exactly this way.)
#[tokio::test]
async fn a_call_of_a_tool_named_end_turn_is_an_ordinary_call() {
    let p = ScriptedProvider::new([
        tool_answer(&[("end", "EndTurn", serde_json::json!({"status": "complete"}))]),
        text_answer("the answer"),
    ]);
    let end_turn = FnTool::arc("EndTurn", true, |_, _| async {
        Ok(ToolOutput::text("complete"))
    });
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            tools: Some(vec![end_turn]),
            ..Default::default()
        },
    );
    let mut events = Vec::new();
    let end = agent.run("question", &mut events).await;

    assert_eq!(end, TurnOutcome::new(StopReason::EndTurn));
    assert_eq!(p.requests().len(), 2);
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "tool", "assistant"]
    );
    assert!(matches!(agent.history().last(),
        Some(Message::Assistant(a)) if a.text() == "the answer"));
}
