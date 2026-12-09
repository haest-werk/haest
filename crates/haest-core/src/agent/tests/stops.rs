//! How a stop ends a plain turn: the human's or a host's, landing as the
//! turn's model call fails, or while its tool runs.

use std::sync::OnceLock;

use super::*;
use crate::{AgentControl, tool::ToolOutput};

/// A turn whose failed model call `stop` stops as it lands: how the turn
/// ended, and every event it told.
async fn stopped_as_the_call_fails(stop: fn(&AgentControl)) -> (TurnOutcome, Vec<LoopEvent>) {
    let mut failed = text_answer("");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("the stream broke".into());
    let p = ScriptedProvider::new([failed]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let control = agent.control();
    let mut events = Vec::new();
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Assistant { .. }) {
            stop(&control);
        }
        events.push(ev);
    };
    let returned = agent.run("go", &mut sink).await;
    (returned, events)
}

/// The turn ends aborted, the stop asked for, and the failed answer still
/// says why the call failed.
fn ended_aborted_telling_the_failure(returned: &TurnOutcome, events: &[LoopEvent]) {
    assert_eq!(returned, &TurnOutcome::new(StopReason::Aborted));
    let (stop, _, error) = end(events);
    assert_eq!((stop, error), (StopReason::Aborted, None));
    let told = events.iter().find_map(|ev| match ev {
        LoopEvent::Assistant { message } => Some(message),
        _ => None,
    });
    let told = told.map(|m| (m.stop_reason, m.error_message.as_deref()));
    assert_eq!(told, Some((StopReason::Error, Some("the stream broke"))));
}

#[tokio::test]
async fn the_human_s_stop_as_the_model_call_fails_ends_the_turn_aborted() {
    let (returned, events) = stopped_as_the_call_fails(AgentControl::abort).await;
    ended_aborted_telling_the_failure(&returned, &events);
}

/// A host's suspend is the human's stop outside a durable run (a
/// supervisor's SIGINT to `-p`).
#[tokio::test]
async fn a_suspend_as_the_model_call_fails_ends_the_turn_aborted() {
    let (returned, events) = stopped_as_the_call_fails(AgentControl::suspend).await;
    ended_aborted_telling_the_failure(&returned, &events);
}

/// T68 review 3, N4: the human stops the turn while a tool runs, input
/// steered meanwhile. The batch's boundary reads none of it: the turn ends
/// aborted, the steering still queued for the caller to hand back.
#[tokio::test]
async fn steering_queued_when_the_human_stops_a_tool_stays_queued() {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let stops = control.clone();
    let tool = FnTool::arc("Work", true, move |_, _| {
        let control = stops.get().expect("set before the turn ran").clone();
        async move {
            control.steer("and then this");
            control.abort();
            Ok(ToolOutput::text("done"))
        }
    });
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Work", json!({}))]),
        text_answer("never asked"),
    ]);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            tools: Some(vec![tool]),
            ..Default::default()
        },
    );
    control.set(agent.control()).unwrap();

    let end = agent.run("go", &mut Vec::new()).await;

    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(p.requests().len(), 1);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    assert_eq!(
        agent.control().take_queued().as_deref(),
        Some("and then this")
    );
}
