//! The output cap every request of the conversation sends (a turn, a side
//! question, the cold compaction summary and a cache pre-warm): the host's
//! (`max_output_tokens`) when it sets one, else the model's catalog row's,
//! else none, the adapter's default.

use tokio_util::sync::CancellationToken;

use crate::{
    agent::test_support::{Opts, agent_with},
    catalog::{ModelFacts, ModelInfo},
    compaction::{CompactionOptions, SummaryPath, compact},
    deps::AgentDeps,
    events::LoopEvent,
    messages::{AssistantMessage, Message},
    testing::{ScriptedProvider, text_answer},
};

/// A catalog whose one row is the test agent's model (`fake:m1`), with an
/// output cap of `.0`; no quiet nudge, so every request is one this asks.
struct Row(u32);

impl ModelFacts for Row {
    fn model_info(&self, spec: &str) -> Option<ModelInfo> {
        let row = ModelInfo::new(spec, 200_000)
            .with_max_output_tokens(self.0)
            .with_nudge_text_end(false);
        (spec == "fake:m1").then_some(row)
    }
}

/// The output cap of each request a conversation with deps `set` sends: a
/// turn, a side question, a compaction whose warm summary is empty (so the
/// cold one goes too), and a cache pre-warm.
async fn caps_sent(set: impl FnOnce(AgentDeps) -> AgentDeps) -> Vec<Option<u32>> {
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
    agent.map_deps(set);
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
    sent.iter().map(|req| req.max_tokens).collect()
}

#[tokio::test]
async fn max_output_tokens_reaches_turns_side_questions_and_compaction() {
    let caps = caps_sent(|deps| deps.with_max_output_tokens(4096)).await;
    assert_eq!(caps, [Some(4096); 5]);
    // 0 clears the cap: with no catalog row, the provider's default (None).
    assert_eq!(
        caps_sent(|deps| deps.with_max_output_tokens(0)).await,
        [None; 5]
    );
}

/// With no cap of the host's, each request sends the model's own, as its
/// vendor's harness does (Claude Code's 128K for Claude 5.5, T147).
#[tokio::test]
async fn with_no_cap_set_every_request_sends_the_catalog_rows() {
    let caps = caps_sent(|deps| deps.with_facts(Row(128_000))).await;
    assert_eq!(caps, [Some(128_000); 5]);
    // A row's cap of 0 is none, as the host's is: the provider's default.
    let row = ModelInfo::new("a:m", 1).with_max_output_tokens(0);
    assert_eq!(row.max_output_tokens, None);
    assert_eq!(caps_sent(|deps| deps.with_facts(Row(0))).await, [None; 5]);
}

/// A cap the host sets wins over the row's, lower or higher; a 0 the host
/// sets is no cap of its own, so the row's holds.
#[tokio::test]
async fn the_hosts_cap_wins_over_the_catalog_rows() {
    for set in [4096, 200_000] {
        let caps = caps_sent(|deps| deps.with_facts(Row(128_000)).with_max_output_tokens(set));
        assert_eq!(caps.await, [Some(set); 5], "{set}");
    }
    let cleared = caps_sent(|deps| deps.with_facts(Row(128_000)).with_max_output_tokens(0));
    assert_eq!(cleared.await, [Some(128_000); 5]);
}
