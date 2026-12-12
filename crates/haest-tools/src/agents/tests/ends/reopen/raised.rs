//! A reopen's budget: held on the conversation's as a spawn's is, so the
//! conversation's cap binds across reopens; and under
//! `subagent_budgets = main` main may name one above the per-agent caps,
//! for a spawn and a reopen alike. Under `capped` the same budgets only
//! tighten, as before.

use std::{sync::Arc, time::Duration};

use haest_core::caps::{ConversationCap, SubagentBudgets, SubagentCaps};
use serde_json::json;

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Rig, agent, call, now, say},
    },
    MSG, NAME, always_capped, answers_after, capped_then_done, finished, main_reopens, reopenable,
    reopens_once,
};
use crate::agents::{AgentError, AgentRef, MAIN_AGENT};

/// Each member at most $0.05, stopping at its third model call, reopenable
/// once; budgets as `budgets` says.
fn budgeted(budgets: SubagentBudgets) -> SubagentCaps {
    SubagentCaps {
        usd: 0.05,
        budgets,
        ..reopenable(1)
    }
}

/// A reopen whose budget does not fit what is left of the conversation's
/// is refused with what is left, and counts as no reopen: a smaller one
/// goes on.
#[tokio::test(start_paused = true)]
async fn a_reopen_whose_budget_does_not_fit_is_refused_with_what_is_left_and_a_smaller_one_runs() {
    let sends = [json!({}), json!({"budget": {"usd": 0.01}})];
    let main = main_reopens(&json!({}), &sends);
    let mut r = Rig::new(main, capped_then_done(), budgeted(SubagentBudgets::Capped));
    // Left at the first SendMessage: 0.075 less main's two calls and the
    // member's three, $0.025.
    r.parent.ledger.set_cap(ConversationCap::Usd(0.075));
    r.turn("go").await;
    let results = r.tool_results();
    let left = AgentError::OverBudget {
        asked: 0.05,
        available: 0.025,
    };
    assert_eq!(
        (results[1].0.as_str(), results[1].1),
        (left.to_string().as_str(), true)
    );
    assert!(
        !results[2].1,
        "the smaller budget is refused: {}",
        results[2].0
    );
    let answers = answers_after(&r, 1).await;
    assert!(answers.len() == 1 && finished(&answers[0]), "{answers:?}");
}

/// Each reopen holds its budget on the conversation's, as a spawn does:
/// once what is left does not hold another, the next reopen is refused,
/// and the spend never passed the cap.
#[tokio::test(start_paused = true)]
async fn the_conversations_cap_binds_across_reopens() {
    let caps = SubagentCaps {
        resumes: 3,
        wake_after: Some(Duration::ZERO),
        ..budgeted(SubagentBudgets::Capped)
    };
    let mut r = Rig::new(reopens_once(), always_capped(), caps);
    let cap = 0.105;
    r.parent.ledger.set_cap(ConversationCap::Usd(cap));
    r.turn("go").await;
    assert!(!r.tool_results()[1].1, "{}", r.tool_results()[1].0);
    assert_eq!(answers_after(&r, 1).await.len(), 1, "the first reopen ran");
    // Spent: main's three calls and the member's six; $0.015 left.
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(refused, Err(AgentError::OverBudget { asked, available }) if asked == 0.05 && available < asked),
        "{refused:?}"
    );
    assert!(r.parent.ledger.usd() <= cap, "{}", r.parent.ledger.usd());
}

/// The spend cap of each start the host saw, in order.
pub(super) fn started_usd(l: &Lifecycle) -> Vec<f64> {
    l.starts().iter().map(|s| s.caps.usd).collect()
}

/// Main starts the member with $0.20, then resumes it with $0.30: what each
/// start runs under.
async fn raised(budgets: SubagentBudgets) -> (Vec<f64>, Vec<String>) {
    let l = Arc::new(Lifecycle::default());
    let main = main_reopens(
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
    let reopen = call(
        "s",
        "SendMessage",
        json!({"to": NAME, "message": MSG, "budget": {"usd": 5}}),
    );
    let main = now(move |_, n| match n {
        0 => vec![big.clone()],
        1 => vec![fits.clone()],
        2 => vec![reopen.clone()],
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
            let main = main_reopens(&json!({}), &[]);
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
