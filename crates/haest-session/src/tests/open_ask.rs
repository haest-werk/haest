//! An approval ask put to the peers and to a terminal at once
//! ([`OpenAsk`]): the first answer wins, the stream says whose it was, and
//! every ask ends in exactly one `approval_answered` or `approval_withdrawn`.

use haest_core::{ShutWorkspace, ToolContext};
use haest_mods::{ApprovalAnswer, ApprovalRequest};
use haest_wire::{Answer, Answerer, Level, Outbound};
use serde_json::json;

use super::support::until;
use crate::{Body, Frame, Hub, SessionError, SessionPrompter, Subscription};

fn request() -> ApprovalRequest {
    ApprovalRequest::new("Bash", "remove the build dir")
        .with_input_preview("rm -rf build")
        .with_tool_use_id("call-7")
}

/// The frames that end ask `ask`, in the stream up to a notice published
/// after it (so everything about the ask is in).
async fn endings(hub: &Hub, sub: &mut Subscription, ask: u64) -> Vec<Outbound> {
    hub.notice(Level::Info, "after");
    let frames = until(sub, |f| {
        matches!(f.body, Body::Wire(Outbound::Notice { .. }))
    })
    .await;
    frames
        .iter()
        .filter_map(|f: &std::sync::Arc<Frame>| match &f.body {
            Body::Wire(
                w @ (Outbound::ApprovalAnswered { ask: a, .. }
                | Outbound::ApprovalWithdrawn { ask: a }),
            ) if *a == ask => Some(w.clone()),
            _ => None,
        })
        .collect()
}

/// The ask names the call it holds up, so a peer shows it on that call, and
/// says what the call does and what it runs, each in its own field.
#[tokio::test]
async fn an_ask_names_its_tool_call() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let open = SessionPrompter::new(hub.clone()).open(&request());
    let frames = until(&mut sub, |f| {
        matches!(f.body, Body::Wire(Outbound::ApprovalAsk(_)))
    })
    .await;
    let Body::Wire(Outbound::ApprovalAsk(asked)) = &frames.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(
        (asked.ask, asked.tool_call_id.as_deref()),
        (open.ask(), Some("call-7"))
    );
    let said = (asked.description.as_str(), asked.preview.as_str());
    assert_eq!(said, ("remove the build dir", "rm -rf build"));
}

/// A peer's answer ends the ask for everyone: the stream says a peer gave
/// it, and the terminal's own answer after it is not the one that counts.
#[tokio::test]
async fn a_peers_answer_wins_and_says_so() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let mut open = SessionPrompter::new(hub.clone()).open(&request());
    let ask = open.ask();

    hub.answer(ask, Answer::Allow).unwrap();
    assert_eq!(open.peer_answer().await, ApprovalAnswer::Allow);
    drop(open);

    let said = Outbound::ApprovalAnswered {
        ask,
        answer: Some(Answer::Allow),
        by: Answerer::Peer,
    };
    assert_eq!(endings(&hub, &mut sub, ask).await, [said]);
}

/// The terminal answers first: its answer counts, the stream says the
/// terminal gave it, and a peer's answer now is refused.
#[tokio::test]
async fn a_terminal_answer_wins_and_a_peers_is_refused() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let open = SessionPrompter::new(hub.clone()).open(&request());
    let ask = open.ask();

    assert_eq!(
        open.answered_at_terminal(ApprovalAnswer::Deny),
        ApprovalAnswer::Deny
    );
    assert!(matches!(
        hub.answer(ask, Answer::Allow),
        Err(SessionError::NoSuchAsk { .. })
    ));

    let said = Outbound::ApprovalAnswered {
        ask,
        answer: Some(Answer::Deny),
        by: Answerer::Terminal,
    };
    assert_eq!(endings(&hub, &mut sub, ask).await, [said]);
}

/// A peer's answer that lands while the terminal's is on its way is the
/// one that counts: what runs is what the stream said, once.
#[tokio::test]
async fn a_peers_answer_that_came_first_beats_the_terminals() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let open = SessionPrompter::new(hub.clone()).open(&request());
    let ask = open.ask();

    hub.answer(ask, Answer::Deny).unwrap();
    assert_eq!(
        open.answered_at_terminal(ApprovalAnswer::AllowAlways),
        ApprovalAnswer::Deny
    );

    let said = Outbound::ApprovalAnswered {
        ask,
        answer: Some(Answer::Deny),
        by: Answerer::Peer,
    };
    assert_eq!(endings(&hub, &mut sub, ask).await, [said]);
}

/// Given up on (the gate's timeout, an interrupt: the race is dropped), the
/// ask is withdrawn once, and nobody can answer it.
#[tokio::test]
async fn an_open_ask_dropped_unanswered_is_withdrawn() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let open = SessionPrompter::new(hub.clone()).open(&request());
    let ask = open.ask();

    drop(open);
    assert!(matches!(
        hub.answer(ask, Answer::Allow),
        Err(SessionError::NoSuchAsk { .. })
    ));
    assert_eq!(
        endings(&hub, &mut sub, ask).await,
        [Outbound::ApprovalWithdrawn { ask }]
    );
}

/// A call an earlier ALWAYS covers runs without an ask: the stream says so
/// as a frame of its own, naming the call, the input it shows (the command
/// that runs) and what the ALWAYS covered, so a peer's record of what was
/// allowed stays complete and opens no card.
#[tokio::test]
async fn an_always_answered_call_is_a_frame_of_its_own() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let req = request().with_key("rm -rf build");
    haest_mods::Prompter::auto_approved(&SessionPrompter::new(hub.clone()), &req);
    let frames = until(&mut sub, |f| {
        matches!(f.body, Body::Wire(Outbound::ApprovalAuto(_)))
    })
    .await;
    let Body::Wire(Outbound::ApprovalAuto(auto)) = &frames.last().unwrap().body else {
        unreachable!()
    };
    assert_eq!(
        (
            auto.tool_name.as_str(),
            auto.tool_call_id.as_deref(),
            auto.description.as_str(),
            auto.preview.as_str(),
            auto.key.as_deref()
        ),
        (
            "Bash",
            Some("call-7"),
            "remove the build dir",
            "rm -rf build",
            Some("rm -rf build")
        )
    );
    let asked = frames
        .iter()
        .any(|f| matches!(f.body, Body::Wire(Outbound::ApprovalAsk(_))));
    assert!(!asked, "nobody is asked");
}

/// Two agents' calls may share an id: a provider that numbers its calls per
/// answer gives every answer `call_0`. So an ask, and a call an earlier
/// ALWAYS lets through, name the subagent whose call it is beside the id
/// (none for the conversation's own agent): a peer ties each to its own
/// agent's call.
#[tokio::test]
async fn the_frames_about_a_call_name_its_agent() {
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let prompter = SessionPrompter::new(hub.clone());
    let ctx = ToolContext::new("/", ShutWorkspace).with_tool_call_id("call_0");
    let main = ApprovalRequest::new("Bash", "d").with_call(&ctx);
    let theirs = ApprovalRequest::new("Bash", "d").with_call(&ctx.with_subagent("a1"));
    let _open = [prompter.open(&main), prompter.open(&theirs)];
    haest_mods::Prompter::auto_approved(&prompter, &main);
    haest_mods::Prompter::auto_approved(&prompter, &theirs);
    hub.notice(Level::Info, "after");
    let frames = until(&mut sub, |f| {
        matches!(f.body, Body::Wire(Outbound::Notice { .. }))
    })
    .await;
    let named: Vec<_> = frames
        .iter()
        .filter_map(|f| match &f.body {
            Body::Wire(w @ (Outbound::ApprovalAsk(_) | Outbound::ApprovalAuto(_))) => {
                let line = serde_json::to_value(w).unwrap();
                let agent = line.get("subagent").cloned();
                Some((line["type"].clone(), line["toolCallId"].clone(), agent))
            }
            _ => None,
        })
        .collect();
    let (ask, auto, call) = (
        json!("approval_ask"),
        json!("approval_auto"),
        json!("call_0"),
    );
    let a1 = Some(json!("a1"));
    assert_eq!(
        named,
        [
            (ask.clone(), call.clone(), None),
            (ask, call.clone(), a1.clone()),
            (auto.clone(), call.clone(), None),
            (auto, call, a1),
        ]
    );
}
