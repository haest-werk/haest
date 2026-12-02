//! `side_question`: answered while a turn runs, from the turn's messages so
//! far, with no frame of its own and nothing added to the conversation; a
//! refusal carries the code a program tells it by.

use haest_core::{
    Message,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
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
    let answer = json!({"response": "It waits on its tool.", "modelSpec": "scripted:m"});
    assert_eq!(reply["result"], answer);
    assert!(
        !frames.iter().any(|f| f.to_string().contains("It waits")),
        "the answer has no frame but its reply: {frames:#?}"
    );

    let asked = &model.requests()[1];
    assert!(asked.tools.is_empty(), "no tools offered");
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
