//! `side_question`: answered while a turn runs, from the turn's messages so
//! far, with no frame of its own and nothing added to the conversation; its
//! cost in its reply and in the conversation's status; a refusal carries
//! the code a program tells it by.

use haest_core::{
    Agent, AgentDeps, AgentOptions, Message, SharedDeps, ShutWorkspace, Tools, Usage,
    caps::ConversationCaps,
    ledger::{Ledger, NoLedgerHooks},
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_session::start;
use serde_json::{Value, json};

use super::{Peer, position, turn, ty};
use crate::testing::{hub, session};

fn side_question(id: &str, question: &str, history: Value) -> Value {
    json!({"v": 1, "id": id, "type": "side_question", "question": question, "history": history})
}

#[tokio::test]
async fn a_side_question_is_answered_while_a_turn_runs_and_the_turn_goes_on() {
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "Wait", json!({}))]),
        text_answer("It waits on its tool."),
        text_answer("done"),
    ]);
    let (s, go) = session(&model, hub());
    let mut peer = Peer::parent(s);

    peer.send(turn("t1", "wait")).await;
    peer.until(|f| ty(f) == "assistant").await;
    let earlier = json!([{"question": "are you there?", "response": "Yes."}]);
    peer.send(side_question("q1", "what are you doing?", earlier))
        .await;
    let mut frames = peer.reply("q1").await;
    let reply = frames.pop().unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    // The scripted answer's usage: billed tokens, no price.
    let unpriced =
        json!({"input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0});
    let answer =
        json!({"response": "It waits on its tool.", "modelSpec": "scripted:m", "usage": unpriced});
    assert_eq!(reply["result"], answer);
    assert!(
        !frames.iter().any(|f| f.to_string().contains("It waits")),
        "the answer has no frame but its reply: {frames:#?}"
    );

    let asked = &model.requests()[1];
    let turn_tools = &model.requests()[0].tools;
    assert_eq!(
        &asked.tools, turn_tools,
        "the turn's tools, so its cache is read"
    );
    let first = &asked.messages[0];
    assert!(matches!(first, Message::User(u) if u.content == "wait"));
    let call = |m: &Message| matches!(m, Message::Assistant(a) if a.tool_calls().next().is_some());
    assert!(asked.messages.iter().any(call), "the running turn's call");
    let last = asked.messages.last().unwrap();
    assert!(matches!(last, Message::User(u) if u.content.contains("what are you doing?")));

    go.notify_one();
    let frames = peer.reply("t1").await;
    assert_eq!(frames.last().unwrap()["result"]["stopReason"], "end_turn");
    position(&frames, |f| ty(f) == "turn_end");
    peer.send(json!({"v": 1, "id": "h", "type": "history"}))
        .await;
    let kept = peer.reply("h").await.pop().unwrap().to_string();
    assert!(kept.contains("done"), "{kept}");
    assert!(!kept.contains("what are you doing?"), "{kept}");
    assert!(!kept.contains("It waits on its tool."), "{kept}");
}

/// A question with nothing in it is refused as an invalid request before
/// any model is asked.
#[tokio::test]
async fn an_empty_side_question_is_refused_with_no_model_call() {
    let model = ScriptedProvider::new([text_answer("No question came through.")]);
    let (s, _) = session(&model, hub());
    let mut peer = Peer::parent(s);

    for (id, question) in [("q1", ""), ("q2", " \n\t ")] {
        peer.send(side_question(id, question, json!([]))).await;
        let reply = peer.reply(id).await.pop().unwrap();
        let refused = (&reply["ok"], &reply["code"]);
        assert_eq!(
            refused,
            (&json!(false), &json!("invalid_request")),
            "{reply}"
        );
    }
    assert!(model.requests().is_empty(), "no model call");
}

/// A failed model call and a reply with no text each come back refused,
/// with their codes; the conversation is not touched by either.
#[tokio::test]
async fn a_side_question_with_no_answer_is_refused_with_its_code() {
    let model = ScriptedProvider::new([tool_answer(&[("c1", "Wait", json!({}))])]);
    let (s, _) = session(&model, hub());
    let mut peer = Peer::parent(s);

    for (id, code) in [("q1", "no_answer"), ("q2", "model_error")] {
        peer.send(side_question(id, "anything?", json!([]))).await;
        let reply = peer.reply(id).await.pop().unwrap();
        assert_eq!(
            (&reply["ok"], &reply["code"]),
            (&json!(false), &json!(code))
        );
        assert!(reply["error"].as_str().is_some_and(|e| !e.is_empty()));
    }
    peer.send(json!({"v": 1, "id": "s", "type": "snapshot"}))
        .await;
    let now = peer.reply("s").await.pop().unwrap();
    assert_eq!(now["result"]["messages"], 0, "{now}");
}

/// What a side question cost is in its reply, in a turn's usage shape, and
/// in the `usd` of a status frame a following peer reads before that reply.
#[tokio::test]
async fn a_side_questions_cost_is_in_its_reply_and_in_the_status_before_it() {
    let mut priced = text_answer("Blue.");
    priced.usage = Usage {
        input: 1200,
        output: 30,
        cost_usd: Some(0.25),
        ..Usage::default()
    };
    let model = ScriptedProvider::new([priced]);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let shared = SharedDeps::new(model.resolver(), "/", ShutWorkspace).with_ledger(ledger.clone());
    let deps = AgentDeps::new(shared, Tools::new(), "");
    let agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    let mut peer = Peer::parent(start(agent, hub()));
    peer.until(|f| ty(f) == "status").await;

    peer.send(side_question("q1", "which colour?", json!([])))
        .await;
    let frames = peer.reply("q1").await;
    let reply = frames.last().unwrap();
    let usage = json!({"input": 1200, "output": 30, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0, "costUsd": 0.25});
    assert_eq!(reply["result"]["usage"], usage, "{reply}");
    position(&frames, |f| ty(f) == "status" && f["usd"] == 0.25);
    assert_eq!(ledger.usd(), 0.25);
}
