//! The rules a reopen keeps (D95), each on purpose: only main reopens; the
//! caps it counts toward; only main's budgets go above the caps; a typed
//! member is never kept; only main reads that a reopen may raise the caps;
//! a refused start gives back what its budget held.

use std::{sync::Arc, time::Duration};

use haest_core::{
    caps::{ConversationCap, SubagentBudgets, SubagentCaps},
    tool::ToolContext,
    workspace::ShutWorkspace,
};
use serde_json::json;
use tokio::{sync::Notify, time::sleep};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        lifecycle::Lifecycle,
        options::Recording,
        support::{Rig, agent, now, say},
    },
    MSG, NAME, always_capped, answers, answers_after, capped_then_done, finished,
    raised::started_usd,
    reopenable, reopenable_no_wake, starts_in_background,
};
use crate::{
    agents::{
        AgentDirectory, AgentError, AgentRef, MAIN_AGENT, Sender, SpawnInput, SpawnOutcome,
        SubagentBudget, agent_tools,
    },
    testkit::input,
};

/// A subagent one deep, to start members and send messages from.
fn sub() -> AgentRef {
    AgentRef {
        name: "sub".into(),
        depth: 1,
    }
}

/// The member [`NAME`], `prompt` its brief, with `budget` USD when given.
fn member(prompt: &str, usd: Option<f64>) -> SpawnInput {
    let budget = usd.map(|usd| SubagentBudget {
        usd,
        time: Duration::ZERO,
    });
    SpawnInput {
        name: Some(NAME.into()),
        budget,
        ..SpawnInput::new(prompt).with_description(NAME)
    }
}

/// What the hub's spawn of `input` for `from` comes to.
async fn spawn(r: &Rig, from: &AgentRef, input: SpawnInput) -> Result<SpawnOutcome, AgentError> {
    r.hub.spawn(from, input, &CancellationToken::new()).await
}

fn finished_now() -> AgentError {
    AgentError::Finished {
        name: NAME.into(),
        running: vec![MAIN_AGENT.to_string()],
    }
}

/// Only main reopens a member, and the person counts as main: another
/// subagent's message to a kept member is refused, telling it to ask main,
/// and leaves it kept; a subagent's SendMessage offers neither a reopen
/// nor its budget, where main's offers both.
#[tokio::test(start_paused = true)]
async fn only_main_reopens_a_member_and_a_peer_is_told_to_ask_main() {
    let caps = SubagentCaps {
        budgets: SubagentBudgets::Capped,
        ..reopenable(1)
    };
    let mut r = Rig::new(starts_in_background(), capped_then_done(), caps);
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    let refused = r.deliver(agent("sub"), NAME, MSG);
    let ask_main = |t: &str| t.contains("only main can resume it") && t.contains("ask main");
    assert!(
        matches!(&refused, Err(AgentError::Refused(t)) if ask_main(t)),
        "{refused:?}"
    );
    let send_of = |me: &AgentRef| {
        let tools = r.hub.tools_for(me);
        tools
            .into_iter()
            .find(|t| t.name() == "SendMessage")
            .unwrap()
    };
    for (me, offers) in [(AgentRef::main(), true), (sub(), false)] {
        let send = send_of(&me);
        let budget = send.parameters()["properties"].get("budget").is_some();
        let reopens = send.description().contains("resumed");
        assert_eq!((budget, reopens), (offers, offers), "{}", me.name);
    }
    let said = r.deliver(Sender::Person("Sam".into()), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && finished(&all[1]), "{all:?}");
}

/// A reopen counts toward `max_concurrent` as a spawn does: with one
/// running already, it is refused, and the member stays kept.
#[tokio::test(start_paused = true)]
async fn a_reopen_counts_toward_max_concurrent() {
    let starts = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        wait: Some(starts.clone()),
        ..Lifecycle::default()
    });
    let caps = SubagentCaps {
        max_concurrent: 1,
        ..reopenable_no_wake(1)
    };
    let mut r = Rig::with_lifecycle(starts_in_background(), capped_then_done(), caps, l);
    starts.notify_one();
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    // Another member holds the one seat while its start waits.
    let hub = r.hub.clone();
    let other = SpawnInput::new("other").with_description("other");
    let running = tokio::spawn(async move {
        hub.spawn(&AgentRef::main(), other, &CancellationToken::new())
            .await
    });
    sleep(Duration::from_secs(1)).await;
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    let too_many = AgentError::TooMany { running: 1, max: 1 };
    assert_eq!(refused, Err(too_many));
    starts.notify_one();
    assert!(running.await.unwrap().is_ok());
    starts.notify_one();
    assert!(
        r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok(),
        "still kept"
    );
    assert!(finished(&answers_after(&r, 2).await[1]));
}

/// Under `main`, only main goes above the caps: a budget asked for from a
/// subagent is cut to the caps, whether the hub is asked directly or the
/// subagent's own Agent tool builds the call.
#[tokio::test(start_paused = true)]
async fn under_main_a_subagents_budget_is_cut_to_the_caps() {
    let caps = SubagentCaps {
        usd: 0.05,
        budgets: SubagentBudgets::Main,
        max_depth: 2,
        ..reopenable(0)
    };
    let l = Arc::new(Lifecycle::default());
    let r = Rig::with_lifecycle(now(|_, _| say("ok")), answers(), caps, l.clone());
    let out = spawn(&r, &sub(), member("p", Some(0.3))).await;
    assert!(out.is_ok(), "{out:?}");
    assert_eq!(started_usd(&l), [0.05], "the hub, asked from a subagent");
    let dir = Arc::new(Recording::default());
    let own = agent_tools(dir.clone(), sub(), r.hub.tool_options(&sub()));
    let call = input(json!({"description": "d", "prompt": "p", "budget": {"usd": 0.3}}));
    let ctx = ToolContext::new("/", ShutWorkspace);
    own[0].execute(call, &ctx).await.unwrap();
    let usd: Vec<f64> = dir.spawns().iter().map(|s| s.budget.unwrap().usd).collect();
    assert_eq!(usd, [0.05], "the subagent's own Agent tool");
}

/// A member whose answer is typed (a program's `schema`) is never kept: its
/// answer would have nowhere to go. A message to it is refused as finished.
#[tokio::test(start_paused = true)]
async fn a_member_with_a_typed_answer_is_never_kept() {
    let r = Rig::new(now(|_, _| say("ok")), always_capped(), reopenable(1));
    let typed = SpawnInput {
        schema: Some(json!({"type": "object"})),
        ..member("p", None)
    };
    let out = spawn(&r, &AgentRef::main(), typed).await.unwrap();
    assert!(out.ending.stopped_early(), "{}", out.text);
    assert!(!out.text.contains("SendMessage"), "{}", out.text);
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert_eq!(refused, Err(finished_now()));
}

/// Under `main`, a capped result offers a bigger budget only to main: a
/// member a subagent started tells that subagent only that main can reopen
/// it.
#[tokio::test(start_paused = true)]
async fn only_main_reads_that_a_reopen_may_raise_the_caps() {
    let caps = SubagentCaps {
        budgets: SubagentBudgets::Main,
        max_depth: 2,
        ..reopenable(1)
    };
    let r = Rig::new(now(|_, _| say("ok")), always_capped(), caps);
    let text = spawn(&r, &sub(), member("p", None)).await.unwrap().text;
    assert!(text.contains("main can resume it"), "{text}");
    assert!(
        !text.contains("budget") && !text.contains("SendMessage"),
        "{text}"
    );
}

/// A start the host refuses gives back the USD its budget held, a spawn's
/// and a reopen's alike: what is left of the conversation's is as before.
#[tokio::test(start_paused = true)]
async fn a_refused_start_gives_back_what_its_budget_held() {
    const REFUSE: &str = "REFUSE";
    let l = Arc::new(Lifecycle {
        refuse: Some(REFUSE),
        on_prompt: true,
        ..Lifecycle::default()
    });
    let caps = SubagentCaps {
        usd: 0.05,
        budgets: SubagentBudgets::Capped,
        ..reopenable_no_wake(1)
    };
    let mut r = Rig::with_lifecycle(starts_in_background(), always_capped(), caps, l);
    r.parent.ledger.set_cap(ConversationCap::Usd(1.0));
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    let before = r.parent.ledger.available();
    let other = SpawnInput {
        name: Some("other".into()),
        ..member(REFUSE, Some(0.05))
    };
    let spawned = spawn(&r, &AgentRef::main(), other).await;
    assert!(
        matches!(spawned, Err(AgentError::Refused(_))),
        "{spawned:?}"
    );
    assert_eq!(r.parent.ledger.available(), before, "a spawn's");
    assert!(r.deliver(agent(MAIN_AGENT), NAME, REFUSE).is_ok());
    let told = answers_after(&r, 2).await;
    assert!(told[1].contains("could not be resumed"), "{told:?}");
    assert_eq!(r.parent.ledger.available(), before, "a reopen's");
}

/// A spawn whose start was in flight at a clear, then refused, frees its
/// name: a fresh member under that name after the clear is kept when it
/// caps, as any is (both are [`NAME`]; the host refuses the "doomed" brief).
#[tokio::test(start_paused = true)]
async fn a_name_freed_after_a_clear_is_kept_again() {
    let starts = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        refuse: Some("doomed"),
        on_prompt: true,
        wait: Some(starts.clone()),
        ..Lifecycle::default()
    });
    let r = Rig::with_lifecycle(starts_in_background(), always_capped(), reopenable(1), l);
    let hub = r.hub.clone();
    let doomed = tokio::spawn(async move {
        let cancel = CancellationToken::new();
        hub.spawn(&AgentRef::main(), member("doomed", None), &cancel)
            .await
    });
    // Its start waits; the conversation is cleared meanwhile; then refused.
    sleep(Duration::from_secs(1)).await;
    r.hub.clear_kept();
    starts.notify_one();
    assert!(doomed.await.unwrap().is_err());
    // The fresh member under the freed name.
    starts.notify_one();
    let fresh = spawn(&r, &AgentRef::main(), member("fresh", None)).await;
    let text = fresh.unwrap().text;
    assert!(text.contains("can be resumed"), "{text}");
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
}
