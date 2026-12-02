//! The model has the conversation's tools in view, so it may call one: no
//! call is ever run, and the text it gave beside the call is the answer.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use serde_json::json;

use super::ask;
use crate::{
    agent::test_support::{FnTool, Opts, agent_with},
    messages::{AssistantPart, Message},
    side_question::SideQuestionError,
    testing::{ScriptedProvider, tool_answer},
    tool::ToolOutput,
};

/// An agent whose one tool, `Look`, says when it ran; its model answers `answer`.
fn with_look(answer: crate::messages::AssistantMessage) -> (crate::agent::Agent, Arc<AtomicBool>) {
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let look = FnTool::arc("Look", true, move |_, _| {
        let flag = flag.clone();
        async move {
            flag.store(true, Ordering::SeqCst);
            Ok(ToolOutput::text("looked"))
        }
    });
    let provider = ScriptedProvider::new([answer]);
    let opts = Opts {
        tools: Some(vec![look]),
        history: vec![Message::user("the word is PELICAN")],
        ..Opts::default()
    };
    (agent_with(&provider, opts).0, ran)
}

#[tokio::test]
async fn a_tool_called_beside_text_is_not_run_and_the_text_is_the_answer() {
    let mut answer = tool_answer(&[("c1", "Look", json!({}))]);
    answer.content.insert(
        0,
        AssistantPart::Text {
            text: "The word is PELICAN.".into(),
        },
    );
    let (agent, ran) = with_look(answer);

    let answered = ask(&agent.view(), "which word?").await.unwrap();
    assert_eq!(answered.response, "The word is PELICAN.");
    assert!(!ran.load(Ordering::SeqCst), "the call was never run");
    assert_eq!(agent.history().len(), 1, "nothing kept");
}

#[tokio::test]
async fn a_tool_call_with_no_text_is_no_answer() {
    let (agent, ran) = with_look(tool_answer(&[("c1", "Look", json!({}))]));

    let err = ask(&agent.view(), "which word?").await.unwrap_err();
    assert!(matches!(err, SideQuestionError::NoAnswer { .. }), "{err:?}");
    assert!(!ran.load(Ordering::SeqCst), "the call was never run");
}
