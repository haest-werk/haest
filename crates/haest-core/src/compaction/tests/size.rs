//! The context a compaction leaves: the next call's size, estimated, then
//! scaled by how the last measured call compared with its own estimate.

use super::*;
use crate::{caps::estimate_request_tokens, provider::ProviderRequest};

/// [`history`] with its last call (the answer at 6) measured at `input` tokens.
fn measured_at(input: u64) -> Vec<Message> {
    let mut h = history();
    if let Message::Assistant(a) = &mut h[6] {
        a.usage.input = input;
    }
    h
}

/// Compacts `history` on a fresh agent; the compaction's size and every request made.
async fn compacted(history: Vec<Message>) -> (CompactionResult, Vec<ProviderRequest>) {
    let p = ScriptedProvider::new([text_answer(&"s".repeat(4_000)), text_answer("done")]);
    let mut agent = agent_with(&p);
    agent.replace_history(history);
    let res = compact(&mut agent, &CancellationToken::new(), &CFG)
        .await
        .unwrap()
        .unwrap();
    let _ = agent.run("next", &mut Vec::<LoopEvent>::new()).await;
    (res, p.requests())
}

/// With no call measured there is nothing to scale by: the size is the next
/// call's own estimate, before its prompt -- system prompt and tools, then the
/// summary and the kept tail.
#[tokio::test]
async fn unmeasured_it_is_what_the_next_call_sends() {
    let (res, reqs) = compacted(measured_at(0)).await;
    let next = &reqs[1];
    let (prompt, before) = next.messages.split_last().expect("the turn's prompt");
    assert!(matches!(prompt, Message::User(u) if u.content == "next"));
    let sent = estimate_request_tokens(&next.system, before, next.sent_tools());
    assert_eq!(res.context_after, sent);
    assert!(res.context_after > 1_000, "the summary is counted");
    let history_alone = estimate_request_tokens("", before, &[]);
    assert!(
        res.context_after > history_alone,
        "so are the prompt and tools"
    );
}

/// A conversation whose last call measured twice its estimate (a tokenizer
/// reading code densely) is sized at twice the estimate after the cut too.
#[tokio::test]
async fn a_measured_conversation_is_scaled_by_its_last_call() {
    let (plain, reqs) = compacted(measured_at(0)).await;
    let summary_call = &reqs[0];
    let last_call =
        estimate_request_tokens(&summary_call.system, &history()[..6], &summary_call.tools);
    let (scaled, _) = compacted(measured_at(2 * last_call)).await;
    assert_eq!(scaled.context_before, 2 * last_call);
    assert_eq!(scaled.context_after, 2 * plain.context_after);
}
