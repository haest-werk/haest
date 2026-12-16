//! A subagent gets the quiet nudge too (T142): its text reply ends its run
//! and is its answer to its parent, and nobody is there to tell it to go
//! on. What its parent gets back is the last answer it showed, never the
//! hidden reply to the nudge; a subagent winding down concludes unnudged.

use async_trait::async_trait;
use haest_core::{
    AgentHooks, Message, SharedDeps, caps::SubagentCaps, catalog::ModelFacts, messages::Nudge,
    provider::ProviderRequest, threshold::Thresholds, wind_down::WindDown,
};
use serde_json::json;

use super::{
    caps,
    support::{CALL_USD, Rig, call, now, say, spawns},
};

/// Facts that opt every model into the quiet nudge.
struct AllNudged;

impl ModelFacts for AllNudged {
    fn nudge_text_end(&self, _spec: &str) -> bool {
        true
    }
}

/// A conversation that can still be woken, so main ends on its text and
/// only the subagent's ends are in question.
struct Wakes;

#[async_trait]
impl AgentHooks for Wakes {
    fn can_wake(&self) -> bool {
        true
    }
}

fn nudged(d: SharedDeps) -> SharedDeps {
    d.with_facts(AllNudged).with_hooks(Wakes)
}

/// Whether `req`'s last message is the quiet nudge.
fn after_nudge(req: &ProviderRequest) -> bool {
    matches!(req.messages.last(), Some(Message::User(u)) if u.nudge == Some(Nudge::Quiet))
}

/// The subagent's answer as main got it: the Agent call's result.
fn handback(r: &Rig) -> String {
    let results = r.tool_results();
    assert_eq!(results.len(), 1, "{results:?}");
    results[0].0.clone()
}

/// A subagent that stops on a progress note is nudged once, takes the
/// step, and hands back the answer it ended on.
#[tokio::test(flavor = "multi_thread")]
async fn a_nudged_subagent_takes_the_step_and_hands_back_its_answer() {
    let mut r = Rig::new(
        spawns(
            json!({"description": "gates", "prompt": "run the gates"}),
            "ok",
        ),
        now(|req, n| match n {
            0 => say("Running the gates."),
            1 => {
                assert!(after_nudge(req), "its second call answers the nudge");
                vec![call("g", "Glob", json!({"pattern": "*.txt"}))]
            }
            _ => say("All gates green."),
        }),
        caps(),
    );
    r.adjust(nudged);
    r.turn("go").await;

    assert_eq!(
        r.provider_sub_tools().len(),
        3,
        "the note, the step, the answer"
    );
    assert_eq!(r.ids("guard").len(), 1, "one nudge, told as a notice");
    assert_eq!(handback(&r), "All gates green.");
}

/// A done answer is nudged, the reply is empty and kept from the parent:
/// the handback is the answer, not the empty reply.
#[tokio::test(flavor = "multi_thread")]
async fn a_nudged_subagents_done_answer_is_what_it_hands_back() {
    let mut r = Rig::new(
        spawns(
            json!({"description": "find", "prompt": "find the bug"}),
            "ok",
        ),
        now(|req, n| match n {
            0 => say("The bug is in x.ts, line 4."),
            _ => {
                assert!(after_nudge(req));
                say("")
            }
        }),
        caps(),
    );
    r.adjust(nudged);
    r.turn("go").await;

    assert_eq!(r.provider_sub_tools().len(), 2);
    assert_eq!(handback(&r), "The bug is in x.ts, line 4.");
}

/// A subagent that asked its parent something hands back the question,
/// whatever it replied to the nudge without a tool call.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_asked_hands_back_its_question() {
    let question = "Which branch should I fix it on, main or dev?";
    let mut r = Rig::new(
        spawns(json!({"description": "fix", "prompt": "fix the bug"}), "ok"),
        now(move |_, n| match n {
            0 => say(question),
            _ => say("Waiting for your answer."),
        }),
        caps(),
    );
    r.adjust(nudged);
    r.turn("go").await;

    assert_eq!(r.provider_sub_tools().len(), 2, "nudged once");
    assert_eq!(handback(&r), question);
}

/// A subagent past its own cap's wind-down concludes as told: its answer
/// is no real end, so no nudge goes out.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_winding_down_is_not_nudged() {
    let mut r = Rig::new(
        spawns(json!({"description": "look", "prompt": "p"}), "ok"),
        // Its first call takes it past 40% of its own cap.
        now(|req, n| match n {
            0 => vec![call("g", "Glob", json!({"pattern": "*.txt"}))],
            _ => {
                assert!(!after_nudge(req), "never nudged");
                say("Found a.txt; stopping at my cap.")
            }
        }),
        SubagentCaps {
            usd: CALL_USD * 2.2,
            ..caps()
        },
    );
    r.adjust(|d| {
        let wind_down = Thresholds::default().wind_down(WindDown::at(0.4).unwrap());
        nudged(d).with_thresholds(wind_down)
    });
    r.turn("go").await;

    assert_eq!(
        r.provider_sub_tools().len(),
        2,
        "the step, then its conclusion"
    );
    assert_eq!(r.ids("guard").len(), 1, "the wind-down notice only");
    assert!(handback(&r).starts_with("Found a.txt; stopping at my cap."));
}
