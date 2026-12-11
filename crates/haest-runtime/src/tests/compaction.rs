//! The host compacts before a model call that would overflow. What the
//! summary calls cost goes on the conversation's ledger once, whether the
//! summary came out or not; an Esc while it is written ends the turn as
//! cancelled, with no failure shown.

use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use haest_core::{
    Agent, AgentControl, AgentDeps, AgentOptions, AssistantMessage, LoopEvent, Message, ModelError,
    Provider, ProviderEvent, ProviderRef, ProviderRequest, ResolvedModel, ShutWorkspace,
    StopReason, Tools, TurnOutcome, Usage,
    caps::ConversationCaps,
    compaction::{compact, needs_compaction},
    ledger::Ledger,
    provider::ProviderStream,
    testing::{ScriptedProvider, text_answer},
};
use tokio_util::sync::CancellationToken;

use crate::{
    RuntimeHooks,
    hooks::Compact,
    testkit::{hooks, settings},
};

/// A conversation on `host` whose last request filled the window, so the
/// next model call compacts first; its ledger has no cap.
fn full(hooks: &RuntimeHooks, provider: impl Into<ProviderRef>) -> (Agent, Ledger) {
    let provider = provider.into();
    let ledger = Ledger::new(ConversationCaps::default(), hooks.clone());
    let resolve = move |_: &str| -> Result<ResolvedModel, ModelError> {
        Ok(ResolvedModel::new(provider.clone(), "m"))
    };
    let shared = haest_core::SharedDeps::new(resolve, "/w", ShutWorkspace);
    let deps = AgentDeps::new(shared, Tools::new(), "")
        .with_hooks(hooks.clone())
        .with_services(hooks.clone())
        .with_facts(hooks.clone())
        .with_turn_caps(hooks.clone())
        .with_ledger(ledger.clone());
    let mut agent = Agent::new(deps, AgentOptions::new("scripted:m"));
    let mut filled = text_answer("earlier answer");
    filled.usage.input = 1_000_000;
    agent.replace_history(vec![Message::user("earlier"), Message::Assistant(filled)]);
    (agent, ledger)
}

async fn turn(agent: &mut Agent) -> TurnOutcome {
    let mut events: Vec<LoopEvent> = Vec::new();
    agent.run("go", &mut events).await
}

/// A reply that is no summary (it says nothing), at a price.
fn priced_nothing(usd: f64) -> AssistantMessage {
    let mut m = AssistantMessage::start("scripted", "m");
    m.usage.cost_usd = Some(usd);
    m
}

#[tokio::test]
async fn a_failed_compaction_goes_on_the_conversations_bill_once() {
    let replies = ScriptedProvider::new([priced_nothing(0.25), priced_nothing(0.5)]);
    let (hooks, _) = hooks(settings());
    let (mut agent, ledger) = full(&hooks, replies.clone());
    let end = turn(&mut agent).await;
    assert_eq!(end.stop_reason, StopReason::Error, "{:?}", end.error);
    assert_eq!(replies.requests().len(), 2, "the warm and the cold summary");
    assert_eq!(ledger.usd(), 0.75);
}

/// Answers the first call with `first`; every call after it runs until it
/// is dropped (a cold summary the human gives up on).
struct FirstThenStuck {
    first: AssistantMessage,
    calls: AtomicUsize,
}

impl Provider for FirstThenStuck {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, _req: ProviderRequest) -> ProviderStream {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            let done = ProviderEvent::Done(self.first.clone());
            return Box::pin(futures::stream::iter([done]));
        }
        Box::pin(futures::stream::pending())
    }
}

/// The ledger was charged only once the summary calls were all back, so a
/// /compact given up while its cold call ran (dropped: the terminal's
/// Ctrl+C) booked nothing, though the warm call it had made was paid for.
#[tokio::test]
async fn a_compaction_given_up_part_way_has_booked_the_calls_that_came_back() {
    let stuck = Arc::new(FirstThenStuck {
        first: priced_nothing(0.25),
        calls: AtomicUsize::new(0),
    });
    let (hooks, _) = hooks(settings());
    let (mut agent, ledger) = full(&hooks, stuck.clone());
    let cancel = CancellationToken::new();
    let compacting = hooks.compact_now(&mut agent, &cancel, Compact::Manual);
    let cold_is_out = async {
        while stuck.calls.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! {
        done = compacting => panic!("the cold call never answers: {done:?}"),
        () = cold_is_out => {}
    }
    // Given up: the compaction was dropped where it waited.
    assert_eq!(ledger.usd(), 0.25, "the warm call is booked");
}

/// A summary call takes a while (tens of seconds on a long conversation) and
/// /compact has no turn spinner, so the human is told it started before the
/// call is made; the loop's own compaction is a part of a turn and stays quiet.
#[tokio::test]
async fn a_manual_compaction_says_it_started_while_the_summary_is_still_written() {
    let stuck = Arc::new(FirstThenStuck {
        first: priced_nothing(0.25),
        calls: AtomicUsize::new(0),
    });
    let (hooks, ui) = hooks(settings());
    let (mut agent, _) = full(&hooks, stuck.clone());
    let cancel = CancellationToken::new();
    let mut compacting = Box::pin(hooks.compact_now(&mut agent, &cancel, Compact::Manual));
    let call_is_out = async {
        while stuck.calls.load(Ordering::SeqCst) < 1 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! {
        done = &mut compacting => panic!("the summary never finishes: {done:?}"),
        () = call_is_out => {}
    }
    let said = ui.infos();
    assert!(
        matches!(said.as_slice(), [one] if one.contains("Compacting")),
        "{said:?}"
    );
    assert_eq!(ui.compacting(), [true], "a host shows it runs");
    // Given up where it waits (the terminal's Ctrl+C after its grace): it
    // still says it ended, or a host would show it running for good.
    drop(compacting);
    assert_eq!(ui.compacting(), [true, false]);
}

/// A /compact given up where it waits leaves nothing marked the human's:
/// the next compaction that does not come through /compact (a mod's, core's
/// `compact` on the same hooks) is haest's own.
#[tokio::test]
async fn a_compaction_given_up_leaves_the_next_one_haests() {
    let stuck = Arc::new(FirstThenStuck {
        first: priced_nothing(0.25),
        calls: AtomicUsize::new(0),
    });
    let (hooks, ui) = hooks(settings());
    let (mut agent, _) = full(&hooks, stuck.clone());
    let cancel = CancellationToken::new();
    let compacting = hooks.compact_now(&mut agent, &cancel, Compact::Manual);
    let cold_is_out = async {
        while stuck.calls.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! {
        done = compacting => panic!("the cold call never answers: {done:?}"),
        () = cold_is_out => {}
    }
    let (mut agent, _) = full(&hooks, ScriptedProvider::new([text_answer("SUMMARY")]));
    let cfg = hooks.compaction_for(agent.model_spec());
    compact(&mut agent, &cancel, &cfg).await.unwrap();
    let manual: Vec<bool> = ui.compactions().iter().map(|(manual, _)| *manual).collect();
    assert_eq!(manual, [false], "a mod's compaction is not the human's");
}

/// The loop's own compaction is a part of a turn, which shows its own activity.
#[tokio::test]
async fn the_loops_own_compaction_says_nothing_of_starting() {
    let cancel = CancellationToken::new();
    let (hooks, ui) = hooks(settings());
    let replies = ScriptedProvider::new([text_answer("SUMMARY")]);
    let (mut agent, _) = full(&hooks, replies);
    hooks
        .compact_now(&mut agent, &cancel, Compact::Auto)
        .await
        .unwrap();
    assert_eq!(ui.infos(), Vec::<String>::new(), "the loop's own is quiet");
    assert_eq!(
        ui.compacting(),
        Vec::<bool>::new(),
        "its turn shows it runs"
    );
}

/// The human presses Esc as each request goes out, once `control` is set.
struct EscOnEveryCall {
    replies: ScriptedProvider,
    control: OnceLock<AgentControl>,
}

impl Provider for EscOnEveryCall {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        if let Some(control) = self.control.get() {
            control.abort();
        }
        self.replies.stream(req)
    }
}

/// The mark a status reports is where compaction runs: a context that fills
/// it compacts before the next call, one token under it does not. A
/// `compact_at` under the window's share is that mark.
#[tokio::test]
async fn the_reported_compaction_mark_is_where_compaction_runs() {
    let mut s = settings();
    s.caps.compact_at = 100_000;
    let (hooks, _) = hooks(s);
    let spec = "scripted:m";
    let mark = hooks.compacts_at(spec).unwrap();
    let cfg = hooks.compaction_for(spec);
    let filled = |input| {
        let mut a = text_answer("a");
        a.usage = Usage::default().with_input(input);
        vec![Message::user("q"), Message::Assistant(a)]
    };
    assert!(needs_compaction(&filled(mark), &cfg), "at {mark}");
    assert!(!needs_compaction(&filled(mark - 1), &cfg), "under {mark}");
    assert_eq!(mark, 100_000);
}

/// The UI hears whose compaction it was: the loop's own check before a call
/// is haest's, the human's /compact is theirs (and nothing stays marked
/// theirs after it). Each says the context its cut emptied.
#[tokio::test]
async fn the_ui_hears_whose_compaction_it_was_and_what_context_it_emptied() {
    let mut answered = text_answer("answer");
    answered.usage.input = 3000;
    let replies =
        ScriptedProvider::new([text_answer("SUMMARY"), answered, text_answer("SUMMARY 2")]);
    let (hooks, ui) = hooks(settings());
    let (mut agent, _) = full(&hooks, replies.clone());
    let end = turn(&mut agent).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{:?}", end.error);
    let cancel = CancellationToken::new();
    let manual = hooks.compact_now(&mut agent, &cancel, Compact::Manual);
    manual.await.unwrap();
    // A scripted answer's own 5 output tokens are context too.
    assert_eq!(ui.compactions(), [(false, 1_000_005), (true, 3005)]);
    assert_eq!(replies.requests().len(), 3);
}

#[tokio::test]
async fn an_esc_while_the_summary_is_written_ends_the_turn_cancelled_with_no_failure_shown() {
    let replies = ScriptedProvider::new([text_answer("SUMMARY"), text_answer("never")]);
    let esc = Arc::new(EscOnEveryCall {
        replies: replies.clone(),
        control: OnceLock::new(),
    });
    let (hooks, ui) = hooks(settings());
    let (mut agent, _) = full(&hooks, esc.clone());
    let _ = esc.control.set(agent.control());
    let end = turn(&mut agent).await;
    assert_eq!(end, TurnOutcome::new(StopReason::Aborted));
    assert_eq!(ui.warnings(), Vec::<String>::new(), "no failure shown");
    assert_eq!(replies.requests().len(), 1, "the summary call only");
}
