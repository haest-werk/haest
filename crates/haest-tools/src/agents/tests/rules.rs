//! What the Rust hub defends beyond the ported tests: the spend rule (the
//! child's cost reaches the parent's turn, the ledger is charged once), and
//! StopAgent plus the post office's refusals.

use haest_core::{
    LoopEvent, StopReason, TurnOutcome, caps::SubagentCaps, messages::ErrorKind, remedy::Limit,
};
use serde_json::json;

use super::{
    caps,
    script::call,
    support::{CALL_USD, Rig, agent, now, say, spawns},
};
use crate::agents::{AgentDirectory, AgentError, AgentRef, Ending, run};

#[tokio::test(flavor = "multi_thread")]
async fn a_childs_spend_counts_in_the_parents_turn_and_is_charged_to_the_ledger_once() {
    let mut r = Rig::new(
        spawns(json!({"description": "x", "prompt": "p"}), "ok"),
        now(|_, _| say("done")),
        caps(),
    );
    r.turn("go").await;
    let child = r.events.iter().find_map(|e| match e {
        LoopEvent::ToolResult { output, .. } => output.child_cost_usd,
        _ => None,
    });
    assert_eq!(child, Some(CALL_USD));
    let turn = r.events.iter().find_map(|e| match e {
        LoopEvent::TurnEnd { usage, .. } => usage.cost_usd,
        _ => None,
    });
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    // Main's two calls and the child's one, in the turn and in the ledger alike.
    assert!(close(turn.unwrap(), 3.0 * CALL_USD));
    assert!(close(r.parent.ledger.usd(), 3.0 * CALL_USD));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_a_running_agent_and_the_post_office_refuses_who_is_not_running() {
    let mut r = Rig::new(
        spawns(
            json!({"description": "slow", "name": "slow", "prompt": "p", "run_in_background": true}),
            "ok",
        ),
        Box::new(|_, _| Box::pin(std::future::pending())),
        caps(),
    );
    r.turn("go").await;
    let main = AgentRef::main();
    assert!(r.deliver(agent(&main.name), "slow", "hurry").is_ok());
    assert!(r.hub.stop("slow"));
    assert!(!r.hub.stop("slow"), "stopped once");
    let finished = |t: &String| t.starts_with("[Agent \"slow\" stopped early]");
    r.settle(|r| r.texts().iter().any(finished)).await;
    let answer = r.texts().into_iter().find(finished).unwrap();
    assert!(answer.contains("stopped early"));
    assert!(
        answer.contains("hurry"),
        "a message it never read comes back with its answer"
    );
    let refused = |to: &str| r.deliver(agent(&main.name), to, "x").unwrap_err();
    assert!(matches!(refused("slow"), AgentError::Finished { running, .. } if running == ["main"]));
    assert!(matches!(refused("ghost"), AgentError::UnknownAgent { name, .. } if name == "ghost"));
}

/// A subagent that stopped early (a cap, a failed model call, a crash) comes
/// back to its parent as an ERROR result, not a normal one: the parent's
/// loop, its hooks and a host reading `is_error` see that it did not finish.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_stopped_early_comes_back_as_an_error_result() {
    let mut r = Rig::new(
        spawns(json!({"description": "looper", "prompt": "p"}), "ok"),
        now(|_, n| {
            vec![call(
                &format!("l{n}"),
                "Glob",
                json!({"pattern": format!("*.{n}")}),
            )]
        }),
        SubagentCaps { steps: 3, ..caps() },
    );
    r.turn("go").await;
    let (answer, is_error) = r.tool_results().remove(0);
    assert!(answer.contains("stopped early"), "{answer}");
    assert!(is_error, "{answer}");
}

/// A subagent whose model call failed tells its parent what sort of failure
/// it was (a spent key is not worth a retry), and the host reads the sort
/// on its ending; one that wound down names the cap it wound down on.
#[test]
fn a_stopped_early_subagent_names_its_failures_sort_and_its_wind_downs_cap() {
    let failed = TurnOutcome::error(StopReason::Error, "no credit")
        .with_error_kind(ErrorKind::PaymentRequired);
    let ending = run::ending(Some(&failed), None);
    let kind = Some(ErrorKind::PaymentRequired);
    assert!(
        matches!(&ending, Ending::Failed { kind: k, .. } if *k == kind),
        "{ending:?}"
    );
    let text = run::answer("partial", Some(&failed), &ending);
    assert!(text.contains(ErrorKind::PaymentRequired.as_str()), "{text}");

    let limit = Limit::SubagentUsd(0.5);
    let wound = TurnOutcome::new(StopReason::EndTurn).with_limit(limit);
    let ending = run::ending(Some(&wound), None);
    assert!(ending.stopped_early());
    assert!(matches!(&ending, Ending::Capped { limit: l, .. } if *l == Some(limit)));
    let text = run::answer("summary", Some(&wound), &ending);
    assert!(text.contains(limit.setting()), "{text}");

    let answered = TurnOutcome::new(StopReason::EndTurn);
    assert_eq!(run::ending(Some(&answered), None), Ending::Answered);
}

/// ... and one that finished is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_that_finished_comes_back_as_a_normal_result() {
    let mut r = Rig::new(
        spawns(json!({"description": "quick", "prompt": "p"}), "ok"),
        now(|_, _| say("done")),
        caps(),
    );
    r.turn("go").await;
    let (_, is_error) = r.tool_results().remove(0);
    assert!(!is_error);
}
