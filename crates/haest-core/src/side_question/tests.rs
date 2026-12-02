//! A side question reads the conversation as it stands (between turns, and
//! while a turn runs a tool), offers the model no tools, and leaves the
//! conversation, its hooks and its ledger as they were.

use std::sync::Arc;

use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, Tools,
    agent::{
        Agent,
        test_support::{FnTool, Opts, agent_with, roles},
    },
    cache::CachePlan,
    caps::ConversationCaps,
    events::LoopEvent,
    ledger::{Ledger, NoLedgerHooks},
    messages::{AssistantMessage, Message, StopReason},
    provider::Effort,
    testing::{ScriptedProvider, text_answer, tool_answer},
    tool::ToolOutput,
};

fn user_text(m: &Message) -> &str {
    match m {
        Message::User(u) => &u.content,
        other => panic!("not a user message: {other:?}"),
    }
}

fn ask(
    view: &AgentView,
    question: &str,
) -> impl Future<Output = Result<SideAnswer, SideQuestionError>> {
    let view = view.clone();
    let question = question.to_string();
    async move {
        view.side_question(&question, &[], &CancellationToken::new())
            .await
    }
}

#[tokio::test]
async fn it_asks_the_conversations_model_with_its_messages_and_no_tools() {
    let provider = ScriptedProvider::new([text_answer("It is a lamp.")]);
    let history = vec![
        Message::user("the lamp is broken"),
        Message::Assistant(text_answer("I will fix the lamp.")),
    ];
    let opts = Opts {
        history,
        ..Opts::default()
    };
    let (mut agent, _) = agent_with(&provider, opts);
    agent.set_effort(Some(Effort::High));

    let answer = ask(&agent.view(), "what is broken?").await.unwrap();
    assert_eq!(answer.response, "It is a lamp.");
    assert_eq!(answer.model_spec, "fake:m1");

    let sent = &provider.requests()[0];
    assert_eq!(sent.system, "sys", "the conversation's system prompt");
    assert_eq!(sent.effort, Some(Effort::High), "the conversation's effort");
    assert!(
        sent.tools.is_empty() && sent.tool_baseline.is_none(),
        "no tools"
    );
    assert!(sent.web_search.is_none(), "no provider-side tool either");
    assert_eq!(
        sent.cache,
        CachePlan::none(),
        "nothing written to the cache"
    );
    assert_eq!(roles(&sent.messages), ["user", "assistant", "user"]);
    assert!(user_text(&sent.messages[2]).contains("what is broken?"));
}

/// Earlier exchanges of the side thread come after the conversation, oldest
/// first, each question with its answer, and the new question last.
#[tokio::test]
async fn earlier_exchanges_come_between_the_conversation_and_the_question() {
    let provider = ScriptedProvider::new([text_answer("Blue.")]);
    let opts = Opts {
        history: vec![Message::user("paint the shed")],
        ..Opts::default()
    };
    let (agent, _) = agent_with(&provider, opts);
    let earlier = [
        SideExchange::new("what are we painting?", "The shed."),
        SideExchange::new("how big is it?", "Small."),
    ];
    let cancel = CancellationToken::new();
    let view = agent.view();
    view.side_question("which colour?", &earlier, &cancel)
        .await
        .unwrap();

    let sent = &provider.requests()[0].messages;
    assert_eq!(
        roles(sent),
        ["user", "user", "assistant", "user", "assistant", "user"]
    );
    assert!(user_text(&sent[1]).contains("what are we painting?"));
    assert!(matches!(&sent[2], Message::Assistant(a) if a.text() == "The shed."));
    assert!(user_text(&sent[3]).contains("how big is it?"));
    assert!(matches!(&sent[4], Message::Assistant(a) if a.text() == "Small."));
    assert!(user_text(&sent[5]).contains("which colour?"));
}

/// No message is added, no hook hears of it, and its cost stays off the
/// conversation's ledger: the answer carries it.
#[tokio::test]
async fn it_leaves_the_conversation_its_hooks_and_its_ledger_alone() {
    let mut priced = text_answer("Yes.");
    priced.usage.cost_usd = Some(2.0);
    let provider = ScriptedProvider::new([priced]);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let opts = Opts {
        history: vec![
            Message::user("hi"),
            Message::Assistant(text_answer("hello")),
        ],
        ledger: Some(ledger.clone()),
        ..Opts::default()
    };
    let (agent, hooks) = agent_with(&provider, opts);

    let answer = ask(&agent.view(), "did I say hi?").await.unwrap();
    assert_eq!(answer.usage.cost_usd, Some(2.0));
    assert_eq!(ledger.usd(), 0.0, "booked nowhere");
    assert_eq!(agent.history().len(), 2);
    assert!(hooks.persisted.lock().unwrap().is_empty());
    assert!(hooks.warnings.lock().unwrap().is_empty());
}

/// Asked while the turn runs a tool, it reads the turn's messages so far:
/// the answer whose call runs is there, that call read as still open, and
/// the turn goes on as if it had never been asked.
#[tokio::test]
async fn it_reads_a_running_turns_messages_and_the_turn_goes_on() {
    let started = Arc::new(Notify::new());
    let go = Arc::new(Notify::new());
    let (on_start, on_go) = (started.clone(), go.clone());
    let wait = FnTool::arc("Wait", false, move |_, _| {
        let (on_start, on_go) = (on_start.clone(), on_go.clone());
        async move {
            on_start.notify_one();
            on_go.notified().await;
            Ok(ToolOutput::text("waited"))
        }
    });
    let provider = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({}))]),
        text_answer("It waits on a tool."),
        text_answer("done"),
    ]);
    let opts = Opts {
        tools: Some(vec![wait]),
        ..Opts::default()
    };
    let (mut agent, hooks) = agent_with(&provider, opts);
    let view = agent.view();
    let side = async {
        started.notified().await;
        let answer = ask(&view, "what are you doing?").await;
        go.notify_one();
        answer
    };
    let mut events = Vec::<LoopEvent>::new();
    let (end, answer) = tokio::join!(agent.run("wait for it", &mut events), side);

    assert_eq!(answer.unwrap().response, "It waits on a tool.");
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    let sent = &provider.requests()[1].messages;
    assert_eq!(roles(sent), ["user", "assistant", "tool", "user"]);
    assert!(matches!(&sent[2], Message::Tool(r) if r.tool_call_id == "w1" && !r.is_error));
    assert!(user_text(&sent[3]).contains("what are you doing?"));

    let kept = agent.history();
    assert_eq!(roles(kept), ["user", "assistant", "tool", "assistant"]);
    assert!(matches!(&kept[2], Message::Tool(r) if r.content == "waited"));
    assert_eq!(hooks.persisted.lock().unwrap().len(), 4, "the turn's own");
    assert_eq!(view.history().len(), 4, "the turn's end published");
}

#[tokio::test]
async fn a_failed_call_is_the_providers_words() {
    let mut failed = AssistantMessage::start("scripted", "m");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("overloaded".into());
    let provider = ScriptedProvider::new([failed]);
    let (agent, _) = agent_with(&provider, Opts::default());
    let err = ask(&agent.view(), "anything?").await.unwrap_err();
    assert!(
        matches!(&err, SideQuestionError::Failed { message, .. } if message == "overloaded"),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_reply_with_no_text_is_no_answer() {
    let provider = ScriptedProvider::new([AssistantMessage::start("scripted", "m")]);
    let (agent, _) = agent_with(&provider, Opts::default());
    let err = ask(&agent.view(), "anything?").await.unwrap_err();
    assert!(matches!(err, SideQuestionError::NoAnswer { .. }), "{err:?}");
}

#[tokio::test]
async fn a_cancelled_question_is_cancelled() {
    let provider = ScriptedProvider::new([text_answer("late")]);
    let (agent, _) = agent_with(&provider, Opts::default());
    let cancel = CancellationToken::new();
    cancel.cancel();
    let err = agent
        .view()
        .side_question("anything?", &[], &cancel)
        .await
        .unwrap_err();
    assert!(
        matches!(err, SideQuestionError::Cancelled { .. }),
        "{err:?}"
    );
}

/// A question with nothing in it is refused before any call.
#[tokio::test]
async fn an_empty_question_is_refused_before_any_call() {
    let provider = ScriptedProvider::new([text_answer("No question came through.")]);
    let (agent, _) = agent_with(&provider, Opts::default());
    for blank in ["", " \n\t "] {
        let err = ask(&agent.view(), blank).await.unwrap_err();
        assert!(matches!(err, SideQuestionError::NoQuestion), "{err:?}");
        assert_eq!(err.usage(), Usage::default(), "nothing spent");
    }
    assert!(provider.requests().is_empty());
}

/// A model spec no provider serves is refused before any call.
#[tokio::test]
async fn a_model_no_provider_serves_is_refused_before_any_call() {
    let models = |spec: &str| Err(ModelError::BadSpec { spec: spec.into() });
    let shared = SharedDeps::new(models, "/", ShutWorkspace);
    let agent = Agent::new(
        AgentDeps::new(shared, Tools::new(), ""),
        AgentOptions::new("nowhere:m"),
    );
    let err = ask(&agent.view(), "anything?").await.unwrap_err();
    assert!(matches!(err, SideQuestionError::Model(_)), "{err:?}");
}

/// A view follows the changes made between turns.
#[tokio::test]
async fn a_view_follows_changes_between_turns() {
    let provider = ScriptedProvider::new([]);
    let (mut agent, _) = agent_with(&provider, Opts::default());
    let view = agent.view();
    agent.replace_history(vec![Message::user("one")]);
    agent.set_model_spec("fake:m2");
    assert_eq!(view.history().len(), 1);
    assert_eq!(view.model_spec(), "fake:m2");
}
