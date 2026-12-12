//! What a status says about the context: nothing before a model call, then
//! what the last call filled, against the window it is measured by. And
//! what it says about the conversation's spend.

use haest_core::{
    Agent, Tools, Usage,
    caps::ConversationCaps,
    ledger::{Ledger, NoLedgerHooks},
    testing::{ScriptedProvider, text_answer},
};
use serde_json::json;

use super::{hub, support::*};
use crate::{Input, SessionHandle, start};

#[tokio::test]
async fn the_status_carries_the_context_the_last_model_call_filled() {
    let mut answer = text_answer("hi");
    answer.usage = Usage::default()
        .with_input(1_000)
        .with_cache_read(30_000)
        .with_output(500);
    let model = ScriptedProvider::new([answer]);
    let session = start(agent(&model, Tools::new()), hub());

    assert_eq!(
        session.snapshot().await.unwrap().context,
        None,
        "no call yet"
    );
    let end = session.turn(Input::human("go")).await.unwrap();
    assert_eq!(end.error, None);
    let now = session.snapshot().await.unwrap();
    assert_eq!(now.context, Some(31_500), "what the call read and wrote");
    assert_eq!(
        now.compact_at, None,
        "a bare agent compacts only when asked"
    );
    session.close().await;
}

/// Does the status, as a peer reads it on the wire, say that some of the
/// conversation's spend is haest's estimate?
async fn spend_estimated(session: &SessionHandle<Agent>) -> bool {
    let now = serde_json::to_value(session.snapshot().await.unwrap()).unwrap();
    now.get("usdEstimated") == Some(&json!(true))
}

/// The conversation's spend says so once a priced call in it was haest's
/// estimate (its stream cut before the provider counted it), so a peer
/// that shows the figure can mark it as approximate; a later counted call
/// does not take that back, and a conversation of counted calls never says
/// it.
#[tokio::test]
async fn the_status_says_when_the_conversations_spend_holds_an_estimate() {
    let mut counted = text_answer("one");
    counted.usage.cost_usd = Some(0.5);
    let mut cut = text_answer("two");
    cut.usage.cost_usd = Some(0.25);
    cut.usage.estimated = true;
    let model = ScriptedProvider::new([counted.clone(), cut, counted]);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let session = start(charged_agent(&model, &ledger), hub());

    // (the turn's input, whether the spend after it holds an estimate)
    for (input, estimated) in [("counted", false), ("cut", true), ("counted again", true)] {
        let end = session.turn(Input::human(input)).await.unwrap();
        assert_eq!(end.error, None);
        assert_eq!(spend_estimated(&session).await, estimated, "after {input}");
    }
    assert_eq!(session.snapshot().await.unwrap().usd, Some(1.25));
    session.close().await;
}

/// The status says the conversation's USD cap, so a peer can show the
/// spend against it (the TUI's `$2.4345/$20`, T147). A new cap (the
/// human's `/budget`, a host's job) goes out on the stream as it is set,
/// and a cap of 0 is no cap: the field goes.
#[tokio::test]
async fn the_status_carries_the_usd_cap_and_follows_a_new_one() {
    use haest_core::caps::ConversationCap;
    use haest_wire::Outbound;

    use crate::Body;

    let model = ScriptedProvider::new([]);
    let caps = ConversationCaps {
        max_usd: 20.0,
        ..ConversationCaps::default()
    };
    let ledger = Ledger::new(caps, NoLedgerHooks);
    let hub = hub();
    let mut stream = hub.subscribe(0);
    let session = start(charged_agent(&model, &ledger), hub);
    let mut was = session.snapshot().await.unwrap().max_usd;
    assert_eq!(was, Some(20.0));
    for (cap, said) in [(40.0, Some(40.0)), (0.0, None)] {
        let set = ledger.clone();
        session
            .with(move |_| Box::pin(async move { set.set_cap(ConversationCap::Usd(cap)) }))
            .await
            .unwrap();
        // The first status that says another cap than the last one.
        let published = loop {
            let frame = stream.recv().await.unwrap();
            if let Body::Wire(Outbound::Status(s)) = &frame.body
                && s.max_usd != was
            {
                break s.max_usd;
            }
        };
        assert_eq!(published, said, "after /budget {cap}");
        was = published;
    }
    let without = serde_json::to_value(session.snapshot().await.unwrap()).unwrap();
    assert_eq!(without.get("maxUsd"), None, "no cap, no field");
    session.close().await;
}

/// A ledger with no USD cap from the start says none.
#[tokio::test]
async fn a_conversation_with_no_usd_cap_says_none() {
    let model = ScriptedProvider::new([]);
    let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
    let session = start(charged_agent(&model, &ledger), hub());
    assert_eq!(session.snapshot().await.unwrap().max_usd, None);
    session.close().await;
}

/// The human's /compact runs as a host's job, and its UI says so on the
/// hub: the stream carries a status of its own while it runs (the last one
/// again, its state `compacting`), a peer that asks meanwhile reads the
/// same, and the status after it says what the conversation was before.
#[tokio::test]
async fn a_compaction_has_a_status_of_its_own_until_it_ends() {
    use haest_wire::{Outbound, State};

    use crate::Body;

    let model = ScriptedProvider::new([]);
    let hub = hub();
    let mut stream = hub.subscribe(0);
    let session = start(agent(&model, Tools::new()), hub.clone());
    let (ui, peer) = (hub.clone(), session.clone());
    let asked = session
        .with(move |_| {
            Box::pin(async move {
                ui.set_compacting(true);
                let asked = peer.snapshot().await.map(|s| s.state);
                ui.set_compacting(false);
                asked
            })
        })
        .await
        .unwrap();
    assert_eq!(
        asked.ok(),
        Some(State::Compacting),
        "a peer asking meanwhile"
    );
    let mut states = Vec::new();
    while states.len() < 3 {
        let frame = stream.recv().await.unwrap();
        if let Body::Wire(Outbound::Status(s)) = &frame.body {
            assert_eq!(s.last_seq + 1, frame.seq, "each says the seq before it");
            states.push(s.state);
        }
    }
    assert_eq!(states, [State::Idle, State::Compacting, State::Idle]);
    session.close().await;
}

/// Input sent while a host's job runs (the human's /compact) waits for the
/// job's end, and the stream says so as it arrives (T96 F2): a status, still
/// `compacting`, that lists it by its text, so a front end that announces
/// what waits (line mode) hears of it then, not once the job is over.
#[tokio::test]
async fn input_sent_during_a_compaction_is_listed_as_it_arrives() {
    use std::sync::Arc;

    use haest_wire::{Outbound, State};
    use tokio::sync::Notify;

    use crate::{Body, Frame};

    // A status in `state` whose one waiting input (none for "") is `text`,
    // counted as one input as well as listed.
    let status = |frame: &Frame, state: State, text: &str| {
        let n = usize::from(!text.is_empty());
        matches!(&frame.body, Body::Wire(Outbound::Status(s))
            if s.state == state && s.queued == n && s.inputs == n
                && s.waiting.len() == n && s.waiting.iter().all(|t| t == text))
    };
    let model = answers(&["done"]);
    let hub = hub();
    let mut stream = hub.subscribe(0);
    let session = start(agent(&model, Tools::new()), hub.clone());
    let release = Arc::new(Notify::new());
    let job = tokio::spawn({
        let (ui, release, session) = (hub.clone(), release.clone(), session.clone());
        async move {
            session
                .with(move |_| {
                    Box::pin(async move {
                        ui.set_compacting(true);
                        release.notified().await;
                        ui.set_compacting(false);
                    })
                })
                .await
        }
    });
    until(&mut stream, |f| status(f, State::Compacting, "")).await;
    let later = session.send_input(Input::human("later")).unwrap();
    until(&mut stream, |f| status(f, State::Compacting, "later")).await;
    release.notify_one();
    within(job).await.unwrap().unwrap();
    assert_eq!(within(later).await.unwrap().error, None, "ran after it");
    session.close().await;
}

/// A compaction is said only between turns: a turn's status stays its own,
/// since saying `running` again would move where the ring keeps the turn
/// from, and nothing a turn runs says it compacts.
#[test]
fn a_compaction_is_said_only_from_idle() {
    use haest_wire::{Outbound, Path, Snapshot, State};

    let hub = hub();
    let mut running = Snapshot::default();
    running.state = State::Running;
    hub.publish(Path::main(), Outbound::Status(running));
    let seq = hub.last_seq();
    hub.set_compacting(true);
    hub.set_compacting(false);
    assert_eq!(hub.last_seq(), seq, "nothing said during a turn");
}
