//! How a stop ends a run: the human's ends it, whatever its turn ended on
//! (an error, a call that waits), and a resume returns its result; a
//! host's suspend leaves it to its resume. The stop is read once, as the
//! turn ends.

use std::sync::OnceLock;

use serde_json::json;

use super::*;
use crate::{
    AgentControl,
    messages::StopReason,
    run::Served,
    session::{INTERRUPTED, repair::check_pairs},
    testing::{text_answer, tool_answer},
};

/// A host suspends mid-batch, and the sink stops the run on its `TurnEnd`:
/// after the turn read its stop. The run ends as that read said, suspended,
/// so the call the suspend kept from starting is the resume's to run.
#[tokio::test]
async fn a_stop_the_sink_makes_on_turn_end_after_a_suspend_leaves_the_run_to_its_resume() {
    let (store, key, log) = (MemoryRunStore::new(), RunKey::new("job"), Log::default());
    let started = Arc::new(Notify::new());
    let signal = started.clone();
    let slow = FnTool::arc("Slow", false, move |_, ctx| {
        let signal = signal.clone();
        async move {
            signal.notify_one();
            ctx.cancel().cancelled().await;
            Ok(ToolOutput::text("stopped"))
        }
    });
    let look = || Probe::new("Look", true, &log).arc();
    let p = ScriptedProvider::new([tool_answer(&[
        ("c1", "Slow", json!({})),
        ("c2", "Look", json!({})),
    ])]);
    let (mut agent, _) = durable(&p, &store, &[slow, look()], None);
    let control = agent.control();
    let stops = control.clone();
    let mut sink = move |ev: LoopEvent| {
        if matches!(ev, LoopEvent::TurnEnd { .. }) {
            stops.abort();
        }
    };
    let going = agent.run_durable(&key, "go", &mut sink);
    let stopper = async {
        started.notified().await;
        control.suspend();
    };
    let (end, ()) = tokio::join!(going, stopper);
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);

    let p2 = ScriptedProvider::new([text_answer("went on")]);
    let (mut again, _) = durable(&p2, &store, &[look()], None);
    let resumed = again.resume_durable(&key, &mut no_events()).await.unwrap();
    assert_eq!(resumed.served, Served::Resumed, "the run never ended");
    assert_eq!(runs(&log), [run("Look", "c2", true)]);
}

/// A run whose model call fails, `stop` stopping it as the failed answer
/// lands: how it ended, and how a second start is served.
async fn stopped_as_the_call_fails(stop: fn(&AgentControl)) -> (StopReason, Served) {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let mut failed = text_answer("");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("the stream broke".into());
    let p = ScriptedProvider::new([failed]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let control = agent.control();
    let mut sink = move |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Assistant { .. }) {
            stop(&control);
        }
    };
    let end = agent.run_durable(&key, "go", &mut sink).await.unwrap();
    let p2 = ScriptedProvider::new([text_answer("went on")]);
    let (mut again, _) = durable(&p2, &store, &[], None);
    let second = again.run_durable(&key, "go", &mut no_events()).await;
    (end.stop_reason, second.unwrap().served)
}

/// The human stops the turn as its model call fails: the run ends aborted,
/// the stop the human asked for, and a second start returns it.
#[tokio::test]
async fn the_human_s_stop_ends_a_run_whose_turn_ended_on_an_error() {
    let ended = stopped_as_the_call_fails(AgentControl::abort).await;
    let over = (StopReason::Aborted, Served::Stored);
    assert_eq!(ended, over, "the run ended");
}

/// A host suspends the run as its model call fails: it ends aborted, the
/// turn cut short, and stays open, so a second start goes on with it.
#[tokio::test]
async fn a_suspend_as_the_model_call_fails_leaves_the_run_to_its_resume() {
    let ended = stopped_as_the_call_fails(AgentControl::suspend).await;
    let open = (StopReason::Aborted, Served::Resumed);
    assert_eq!(ended, open, "the run stays open");
}

/// A run on `store` whose one call says it waits, `stop` stopping the turn
/// as it does: the agent, and how the run ended.
async fn stopped_as_a_call_waits(
    stop: fn(&AgentControl),
    store: &MemoryRunStore,
) -> (Agent, StopReason) {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let stops = control.clone();
    let wait = FnTool::arc("Wait", false, move |_, _| {
        let stops = stops.clone();
        async move {
            stop(stops.get().expect("set before the turn ran"));
            Ok(ToolOutput::waiting("waiting for go"))
        }
    });
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Wait", json!({}))])]);
    let (mut agent, _) = durable(&p, store, &[wait], None);
    control.set(agent.control()).unwrap();
    let (key, mut sink) = (RunKey::new("job"), no_events());
    let end = agent.run_durable(&key, "go", &mut sink).await.unwrap();
    (agent, end.stop_reason)
}

/// The human stops the turn as a call says it waits: the run does not
/// wait, since nothing would wake it the human did not want; it ends
/// aborted, and the call is answered interrupted.
#[tokio::test]
async fn the_human_s_stop_ends_a_run_whose_call_waits() {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let (agent, stop) = stopped_as_a_call_waits(AgentControl::abort, &store).await;
    assert_eq!(stop, StopReason::Aborted);
    assert!(!agent.holds_open_calls());
    let history = check_pairs(agent.history().to_vec()).unwrap();
    let c1 = history.iter().find_map(|m| match m {
        Message::Tool(r) if r.tool_call_id == "c1" => Some(r),
        _ => None,
    });
    assert_eq!(c1.map(|r| r.content.as_str()), Some(INTERRUPTED));

    let p2 = ScriptedProvider::new([]);
    let (mut again, _) = durable(&p2, &store, &[], None);
    let second = again.run_durable(&key, "go", &mut no_events()).await;
    assert_eq!(second.unwrap().served, Served::Stored, "the run ended");
}

/// A host suspends the turn as a call says it waits: only the human's stop
/// ends a wait, so the run still waits, its call held open for what wakes
/// it.
#[tokio::test]
async fn a_suspend_as_a_call_waits_leaves_the_run_waiting() {
    let store = MemoryRunStore::new();
    let (agent, stop) = stopped_as_a_call_waits(AgentControl::suspend, &store).await;
    assert_eq!(stop, StopReason::Waiting);
    assert!(agent.holds_open_calls());
}

/// T57 round 2 C-B4: a fresh run that begins in a busy period the human
/// stopped first ends aborted before it read its input: nothing is
/// journaled (no run under the key, so a later start with that input runs
/// it fresh), nothing is in history, and the ending says its input is
/// unread. Without the stop it runs.
#[tokio::test]
async fn a_fresh_run_begun_stopped_journals_nothing_and_leaves_its_input_unread() {
    for stops in [true, false] {
        let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
        let p = ScriptedProvider::new([text_answer("ran")]);
        let (mut agent, _) = durable(&p, &store, &[], None);
        let control = agent.control();
        let busy = control.busy();
        if stops {
            control.abort();
        }
        let end = agent
            .run_durable(&key, "typed", &mut no_events())
            .await
            .unwrap();
        drop(busy);
        assert_eq!(end.input_unread, stops, "stops: {stops}");
        assert_eq!(end.to_turn_outcome().input_unread, stops, "stops: {stops}");
        let reason = if stops {
            StopReason::Aborted
        } else {
            StopReason::EndTurn
        };
        assert_eq!(end.stop_reason, reason, "stops: {stops}");
        let stored = crate::run::RunStore::load(&store, &key).await.unwrap();
        assert_eq!(stored.is_some(), !stops, "stops: {stops}: {stored:?}");
        assert_eq!(agent.history().is_empty(), stops, "stops: {stops}");
    }
}
