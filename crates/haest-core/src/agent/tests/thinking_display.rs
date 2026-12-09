//! The thinking display the deps set reaches every request the conversation
//! sends: a turn, a side question, the compaction warm summary request and
//! a cache pre-warm (PLAN.md D81).

use tokio_util::sync::CancellationToken;

use crate::{
    agent::test_support::{Opts, agent_with},
    compaction::{CompactionOptions, SummaryPath, compact},
    events::LoopEvent,
    messages::{AssistantMessage, Message},
    provider::{Effort, ThinkingDisplay},
    testing::{ScriptedProvider, text_answer},
};

#[tokio::test]
async fn every_request_of_the_conversation_asks_for_the_display_its_deps_set() {
    let mut ping = AssistantMessage::start("scripted", "m");
    ping.usage.cache_read = 1;
    let provider = ScriptedProvider::new([
        text_answer("c done"),
        text_answer("a"),
        text_answer("THE SUMMARY"),
        ping,
    ]);
    let history = vec![
        Message::user("a"),
        Message::Assistant(text_answer("a done")),
        Message::user("b"),
        Message::Assistant(text_answer("b done")),
    ];
    let opts = Opts {
        history,
        ..Opts::default()
    };
    let (mut agent, _) = agent_with(&provider, opts);
    agent.map_deps(|deps| deps.with_thinking_display(ThinkingDisplay::Summarized));
    agent.set_effort(Some(Effort::High));
    let cancel = CancellationToken::new();

    let turn = agent.run("c", &mut Vec::<LoopEvent>::new()).await;
    assert!(turn.error.is_none(), "{turn:?}");
    let view = agent.view();
    let side = view.side_question("Which letter came first?", &[], &cancel);
    side.await.unwrap();
    let keep_the_last_turn = CompactionOptions {
        context_window: 1,
        threshold: 0.0,
        ceiling: None,
        keep_recent: 2,
        instructions: None,
    };
    let compacted = compact(&mut agent, &cancel, &keep_the_last_turn).await;
    assert_eq!(compacted.unwrap().unwrap().path, SummaryPath::Warm);
    agent.warm_cache(&cancel).await.unwrap();

    let sent = provider.requests();
    assert_eq!(sent.len(), 4);
    assert!(sent[3].prewarm);
    let asked: Vec<_> = sent.iter().map(|req| req.thinking_display).collect();
    assert_eq!(asked, [ThinkingDisplay::Summarized; 4]);
}

#[tokio::test]
async fn max_output_tokens_reaches_turns_side_questions_and_compaction() {
    let mut ping = AssistantMessage::start("scripted", "m");
    ping.usage.cache_read = 1;
    let provider = ScriptedProvider::new([
        text_answer("c done"),
        text_answer("a"),
        text_answer(""),
        text_answer("THE COLD SUMMARY"),
        ping,
    ]);
    let history = vec![
        Message::user("a"),
        Message::Assistant(text_answer("a done")),
        Message::user("b"),
        Message::Assistant(text_answer("b done")),
    ];
    let opts = Opts {
        history,
        ..Opts::default()
    };
    let (mut agent, _) = agent_with(&provider, opts);
    agent.map_deps(|deps| deps.with_max_output_tokens(4096));
    let cancel = CancellationToken::new();

    let turn = agent.run("c", &mut Vec::<LoopEvent>::new()).await;
    assert!(turn.error.is_none(), "{turn:?}");
    let view = agent.view();
    view.side_question("Which letter came first?", &[], &cancel)
        .await
        .unwrap();
    let keep_the_last_turn = CompactionOptions {
        context_window: 1,
        threshold: 0.0,
        ceiling: None,
        keep_recent: 2,
        instructions: None,
    };
    let compacted = compact(&mut agent, &cancel, &keep_the_last_turn).await;
    assert_eq!(compacted.unwrap().unwrap().path, SummaryPath::Cold);
    agent.warm_cache(&cancel).await.unwrap();

    let sent = provider.requests();
    assert_eq!(sent.len(), 5);
    assert!(sent[4].prewarm);
    let caps: Vec<_> = sent.iter().map(|req| req.max_tokens).collect();
    assert_eq!(caps, [Some(4096); 5]);

    // 0 clears the cap back to the provider's default (None).
    agent.map_deps(|deps| deps.with_max_output_tokens(0));
    assert_eq!(agent.deps().shared().max_output_tokens(), None);
}
