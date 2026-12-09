//! How a stop ends a plain turn: the human's or a host's, landing as the
//! turn's model call fails.

use super::*;
use crate::AgentControl;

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

/// T57 F1: input steered while a tool ran, when the person stops the turn at
/// that boundary, is not read: it does not land in history behind the stop,
/// it stays queued for whoever hands it back (the session driver's
/// `withdraw`, or the caller's next turn).
#[tokio::test]
async fn a_steer_queued_as_the_person_stops_a_tool_step_stays_unread() {
    let read = FnTool::arc("Read", true, |_, _| async {
        Ok(crate::tool::ToolOutput::text("file text"))
    });
    let p = ScriptedProvider::new([
        tool_answer(&[("r", "Read", json!({}))]),
        text_answer("done"),
    ]);
    let (mut agent, _) = agent_with(
        &p,
        Opts {
            tools: Some(vec![read]),
            ..Default::default()
        },
    );
    let control = agent.control();
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::ToolResult { .. }) {
            control.steer("late");
            control.abort();
        }
    };

    let returned = agent.run("go", &mut sink).await;

    assert_eq!(returned.stop_reason, StopReason::Aborted);
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    assert_eq!(p.requests().len(), 1, "no model call after the stop");
    assert_eq!(control.take_queued().as_deref(), Some("late"));
}
