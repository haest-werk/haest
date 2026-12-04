//! The session's spend under the composer is marked approximate once some
//! of it is haest's estimate of a call cut before its provider counted it.

use super::*;

/// A status that says the conversation has spent `usd`, `estimated` or not.
fn spent(state: State, usd: f64, estimated: bool) -> Outbound {
    Outbound::Status(Snapshot {
        state,
        session: "s".into(),
        model_spec: MODEL.into(),
        usd: Some(usd),
        usd_estimated: estimated,
        ..Snapshot::default()
    })
}

/// A model call of the running turn that cost `usd`, `estimated` or not.
fn call(seq: u64, usd: f64, estimated: bool) -> Frame {
    let mut message = AssistantMessage::start("p", "m");
    message.usage.input = 1200;
    message.usage.cost_usd = Some(usd);
    message.usage.estimated = estimated;
    loop_frame(seq, LoopEvent::Assistant { message })
}

/// Is the session's figure on the spend row marked approximate?
fn session_marked(fed: &Fed) -> bool {
    let row = text(&fed.row.footer(200)[1]);
    let session = row.split("session ").nth(1).expect("the session's spend");
    session.starts_with('≈')
}

/// While a turn runs, an estimated call in it marks the session's spend at
/// once, before any status says so; the status after it keeps the mark,
/// and so does a later turn whose calls were all counted.
#[test]
fn an_estimated_call_marks_the_sessions_spend_from_then_on() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let start = |seq| {
        let ev = LoopEvent::ToolCallStart {
            id: "c1".into(),
            name: "Bash".into(),
        };
        loop_frame(seq, ev)
    };
    fed.on(&wire_frame(1, spent(State::Idle, 0.01, false)), now);
    fed.on(&start(2), now);
    fed.on(&call(3, 0.0005, false), now);
    assert!(!session_marked(&fed), "every call counted");

    fed.on(&call(4, 0.0005, true), now);
    assert!(session_marked(&fed), "the running turn's call was cut");
    fed.on(&wire_frame(5, spent(State::Running, 0.011, true)), now);
    assert!(session_marked(&fed), "the status says it too");

    let usage = Usage {
        cost_usd: Some(0.001),
        estimated: true,
        ..Usage::default()
    };
    let end = LoopEvent::TurnEnd {
        stop_reason: StopReason::EndTurn,
        usage,
        duration_ms: 1,
        error: None,
        limit: None,
    };
    fed.on(&loop_frame(6, end), now);
    assert!(session_marked(&fed), "the turn ended");
    fed.on(&wire_frame(7, spent(State::Idle, 0.011, true)), now);
    fed.on(&start(8), now);
    fed.on(&call(9, 0.0005, false), now);
    assert!(session_marked(&fed), "a later counted turn");
}
