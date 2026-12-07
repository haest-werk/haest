//! A subagent that wound down did not finish its work, however it concluded:
//! it comes back to its parent as stopped early, an error result naming the
//! meter it wound down on.

use super::*;
use haest_core::threshold::Scope;

/// A subagent told to wind down near its own cap that concludes after the
/// notice comes back as stopped early.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_wound_down_comes_back_as_stopped_early() {
    let mut r = Rig::new(
        spawns(json!({"description": "mid", "prompt": "p"}), "ok"),
        // Its first call takes it past 40% of its own cap and asks for a
        // tool, so a boundary tells it to wind down; then it concludes.
        now(|_, n| match n {
            0 => vec![call("g", "Glob", json!({"pattern": "*"}))],
            _ => say("what I have"),
        }),
        SubagentCaps {
            usd: CALL_USD * 2.2,
            ..caps()
        },
    );
    r.adjust(wind_down_at(0.4));
    r.turn("go").await;
    assert_eq!(r.ids("guard").len(), 1, "it was told to wind down");
    let (answer, is_error) = r.tool_results().remove(0);
    assert!(answer.contains("what I have"), "{answer}");
    assert!(answer.contains("stopped early"), "{answer}");
    let meter = Meter::Usd(Scope::Turn).to_string();
    assert!(answer.contains(&meter), "{answer}");
    assert!(is_error, "{answer}");
}

/// A host's own wind-down on the context's size, a meter no setting caps:
/// it fires at the first step boundary.
struct ContextFull;

impl Threshold for ContextFull {
    fn meter(&self) -> Meter {
        Meter::ContextTokens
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
        "the context is nearly full".into()
    }
}

/// Regression: a subagent that wound down on a meter with no setting behind
/// it (a host's own threshold on the context's size) came back to its parent
/// as one that finished: its ending looked for the cap, and found none.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_wound_down_on_a_meter_with_no_cap_comes_back_as_stopped_early() {
    let mut r = Rig::new(
        now(|_, _| say("-")),
        now(|_, n| match n {
            0 => vec![call("g", "Glob", json!({"pattern": "*"}))],
            _ => say("what I have"),
        }),
        caps(),
    );
    r.adjust(|d| d.with_thresholds(Thresholds::default().try_with(ContextFull).unwrap()));
    let brief = SpawnInput {
        description: "mid".into(),
        prompt: "p".into(),
        ..Default::default()
    };
    let cancel = CancellationToken::new();
    let out = r
        .hub
        .spawn(&AgentRef::main(), brief, &cancel)
        .await
        .unwrap();
    assert_eq!(r.ids("guard").len(), 1, "it was told to wind down");
    assert!(out.ending.stopped_early(), "{:?}", out.ending);
    assert!(out.text.contains("what I have"), "{}", out.text);
    let meter = Meter::ContextTokens.to_string();
    assert!(out.text.contains(&meter), "{}", out.text);
}
