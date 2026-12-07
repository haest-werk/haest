//! `subagent_budgets = main`: main may name a budget above the per-agent
//! caps, for a spawn and a resume alike; only the conversation's caps bind
//! it. Under `capped` the same budgets only tighten, as before.

use std::sync::Arc;

use haest_core::caps::{ConversationCap, SubagentBudgets, SubagentCaps};
use serde_json::json;

use super::{
    super::super::{
        lifecycle::{Lifecycle, Step},
        support::{Rig, call, now, say},
    },
    NAME, answers_after, capped_then_done, finished, main_resumes, resumable,
};
use crate::agents::{AgentError, AgentRef};

/// Each member at most $0.05, stopping at its third model call, resumable
/// once; budgets as `budgets` says.
fn budgeted(budgets: SubagentBudgets) -> SubagentCaps {
    SubagentCaps {
        usd: 0.05,
        budgets,
        ..resumable(1)
    }
}

/// The spend cap of each start the host saw, in order.
fn started_usd(l: &Lifecycle) -> Vec<f64> {
    let starts = l.steps().into_iter().filter_map(|s| match s {
        Step::Start { start, .. } => Some(start.caps.usd),
        Step::End { .. } => None,
    });
    starts.collect()
}

/// Main starts the member with $0.20, then resumes it with $0.30: what each
/// start runs under.
async fn raised(budgets: SubagentBudgets) -> (Vec<f64>, Vec<String>) {
    let l = Arc::new(Lifecycle::default());
    let main = main_resumes(
        &json!({"budget": {"usd": 0.2}}),
        &[json!({"budget": {"usd": 0.3}})],
    );
    let mut r = Rig::with_lifecycle(main, capped_then_done(), budgeted(budgets), l.clone());
    r.turn("go").await;
    let answers = answers_after(&r, 1).await;
    (started_usd(&l), answers)
}

/// Under `main`, a spawn and a resume above `subagent_usd` are taken as
/// asked, and run.
#[tokio::test(start_paused = true)]
async fn under_main_a_spawn_and_a_resume_above_the_cap_run_under_what_main_asked() {
    let (usd, answers) = raised(SubagentBudgets::Main).await;
    assert_eq!(usd, [0.2, 0.3]);
    assert!(answers.len() == 1 && finished(&answers[0]), "{answers:?}");
}

/// Under `capped`, the same budgets only tighten, as before: both run at
/// `subagent_usd`.
#[tokio::test(start_paused = true)]
async fn under_capped_the_same_budgets_are_cut_to_the_cap_as_before() {
    let (usd, answers) = raised(SubagentBudgets::Capped).await;
    assert_eq!(usd, [0.05, 0.05]);
    assert!(answers.len() == 1 && finished(&answers[0]), "{answers:?}");
}

/// Under `main`, a budget past what is left of the conversation's is still
/// refused with what is left, a spawn's and a resume's.
#[tokio::test(start_paused = true)]
async fn under_main_a_budget_past_what_is_left_of_the_conversation_is_refused_with_what_is_left() {
    let agent = |id: &str, usd: f64| {
        let input =
            json!({"description": NAME, "name": NAME, "prompt": "p", "budget": {"usd": usd}});
        call(id, "Agent", input)
    };
    let (big, fits) = (agent("a", 5.0), agent("b", 0.1));
    let resume = call(
        "s",
        "SendMessage",
        json!({"to": NAME, "message": super::MSG, "budget": {"usd": 5}}),
    );
    let main = now(move |_, n| match n {
        0 => vec![big.clone()],
        1 => vec![fits.clone()],
        2 => vec![resume.clone()],
        _ => say("ok"),
    });
    let mut r = Rig::new(main, capped_then_done(), budgeted(SubagentBudgets::Main));
    // Half a cent over, so what is left is never a hair under a cent.
    r.parent.ledger.set_cap(ConversationCap::Usd(1.005));
    r.turn("go").await;
    let results = r.tool_results();
    let refused = |available| AgentError::OverBudget {
        asked: 5.0,
        available,
    };
    // Spent before the first: main's first call.
    assert_eq!(results[0], (refused(0.995).to_string(), true));
    assert!(
        results[1].1,
        "the member stopped at its cap: {}",
        results[1].0
    );
    // Before the resume: main's three calls and the member's three.
    assert_eq!(results[2], (refused(0.945).to_string(), true));
}

/// A capped member's result tells its starter it can be resumed with
/// SendMessage, and names a bigger budget only under `main`; SendMessage
/// takes a `budget` only while resumes are on.
#[tokio::test(start_paused = true)]
async fn a_capped_result_names_a_bigger_budget_only_under_main() {
    for budgets in [SubagentBudgets::Capped, SubagentBudgets::Main] {
        for resumes in [0, 1] {
            let caps = SubagentCaps {
                resumes,
                ..budgeted(budgets)
            };
            let main = main_resumes(&json!({}), &[]);
            let mut r = Rig::new(main, capped_then_done(), caps);
            r.turn("go").await;
            let (text, on) = (&r.tool_results()[0].0, resumes > 0);
            let what = format!("{budgets:?}, resumes {resumes}: {text}");
            assert_eq!(text.contains("SendMessage"), on, "{what}");
            let bigger = on && budgets == SubagentBudgets::Main;
            assert_eq!(text.contains("budget"), bigger, "{what}");
            let send = r.hub.tools_for(&AgentRef::main())[1].parameters();
            let takes = send["properties"].get("budget").is_some();
            assert_eq!(takes, on, "{what}");
        }
    }
}
