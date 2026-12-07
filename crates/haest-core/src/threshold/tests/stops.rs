//! How a host's stop ends the turn: with the limit behind its reading, or,
//! with none, as an error that never claims the model's output limit
//! ([`TurnOutcome::stop_reason`](crate::TurnOutcome::stop_reason)).

use super::*;

#[tokio::test]
async fn a_hosts_stop_ends_the_turn_before_the_next_model_call_with_the_hosts_remedy() {
    let p = ScriptedProvider::new(echoes(5));
    let mine = host(Meter::Steps, Mark::at(2.0), Action::Stop, Rearm::Never);
    let (mut agent, _) = agent(&p, capped(|c| c.max_turn_steps = 10), vec![mine]);
    agent.map_deps(|d| {
        d.with_remedies(Remedies::new(|limit| {
            matches!(limit, Limit::TurnSteps(10)).then(|| "RAISE IT".into())
        }))
    });
    let events = collect(&mut agent, "go").await;
    assert_eq!(p.requests().len(), 2);
    let (stop, _, error) = end(&events);
    assert_eq!(stop, StopReason::MaxTokens);
    assert_eq!(error.as_deref(), Some("Turn stopped: HOST at 2 RAISE IT"));
}

/// No [`Limit`] reads the context's tokens, and with no turn caps no meter
/// has one: each stop is past its mark once the first call sent 600 tokens.
/// The turn ends as a host's `Err` from `before_model_call` does: an error,
/// the host's words as its cause.
#[tokio::test]
async fn a_hosts_stop_with_no_limit_behind_it_ends_the_turn_as_an_error_in_its_words() {
    let window = |w| capped(|c| c.context_window = w);
    let cases = [
        (Meter::ContextTokens, 500.0, Opts::default(), "HOST at 600"),
        (Meter::ContextTokens, 500.0, window(1000), "HOST at 600"),
        (Meter::Steps, 1.0, Opts::default(), "HOST at 1"),
    ];
    let sent = Usage {
        input: 600,
        ..Default::default()
    };
    for (meter, at, opts, says) in cases {
        let p = ScriptedProvider::new([
            with_usage(echo("a", serde_json::json!({})), &sent),
            text_answer("never sent"),
        ]);
        let mine = host(meter, Mark::at(at), Action::Stop, Rearm::Never);
        let (mut agent, _) = agent(&p, opts, vec![mine]);
        let events = collect(&mut agent, "go").await;
        assert_eq!(p.requests().len(), 1, "{meter}: no second call");
        let end = events.last().and_then(LoopEvent::to_turn_outcome).unwrap();
        let ended = (end.stop_reason, end.limit, end.error.as_deref());
        assert_eq!(ended, (StopReason::Error, None, Some(says)), "{meter}");
    }
}
