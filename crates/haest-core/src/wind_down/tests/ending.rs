//! How a turn that wound down ends: it names the meter, on any meter, and
//! no cap.

use super::*;
use crate::messages::StopReason;

/// A host's own wind-down on a meter, from its first step boundary.
struct HostWindDown(Meter);

impl Threshold for HostWindDown {
    fn meter(&self) -> Meter {
        self.0
    }
    fn mark(&self) -> Mark {
        Mark::at(0.0)
    }
    fn action(&self) -> Action {
        Action::WindDown
    }
    fn rearm(&self) -> Rearm {
        Rearm::NextTurn
    }
    fn text(&self, _: &Reading) -> String {
        "conclude".into()
    }
}

/// Regression: a turn that answered after its wind-down notice said so only
/// as the cap of the meter it wound down on, so a meter no setting caps (the
/// context's size) left no trace, and a turn meter whose cap is off named
/// that unused setting. The ending names the meter, and `limit` stays the
/// cap that stopped the turn: none did.
#[tokio::test]
async fn a_turn_that_wound_down_names_its_meter_and_no_cap() {
    for meter in [Meter::ContextTokens, Meter::Tokens(Scope::Turn)] {
        let p = ScriptedProvider::new([costs("a", "Echo", 0.0), text_answer("what I have")]);
        // A turn cap is on; the turn's token cap is off.
        let (mut agent, _) = agent_with(&p, capped(|l| l.max_turn_usd = 1.0));
        agent.map_deps(|d| {
            d.with_thresholds(Thresholds::default().try_with(HostWindDown(meter)).unwrap())
        });
        let mut events = Vec::new();
        let end = agent.run("go", &mut events).await;
        assert_eq!(notices(&events), 1, "{meter}: told once");
        let ended = (end.stop_reason, end.wound_down, end.limit);
        assert_eq!(ended, (StopReason::EndTurn, Some(meter), None), "{meter}");
    }
}
