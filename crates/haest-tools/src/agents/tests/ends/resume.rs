//! T46: a subagent that stopped at a cap goes on when it is sent a message,
//! with `subagent_resumes` on: a new turn on its history, under a fresh
//! round of its caps, its answer arriving once as a background answer does.
//! On the matrix's harness, on paused time.

mod kept;
mod raised;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    AssistantPart, Message,
    caps::{ConversationCap, SubagentBudgets, SubagentCaps},
    provider::ProviderRequest,
};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use super::{
    super::{
        caps,
        support::{Rig, Script, agent, call, now, say},
    },
    NAME, member_answers,
};
use crate::agents::{AgentError, MAIN_AGENT};

/// What main sends the member to resume it.
const MSG: &str = "go on";

/// Each member stops at its third model call; `resumes` of it allowed.
fn resumable(resumes: u32) -> SubagentCaps {
    SubagentCaps {
        steps: 3,
        resumes,
        ..caps()
    }
}

/// A Glob call for model call `n`, a pattern of its own each.
fn glob(n: usize) -> Vec<AssistantPart> {
    let input = json!({"pattern": format!("*.{n}")});
    vec![call(&format!("g{n}"), "Glob", input)]
}

/// Whether `req` is a resumed turn's: its history holds main's message.
fn resumed(req: &ProviderRequest) -> bool {
    (req.messages.iter()).any(|m| matches!(m, Message::User(u) if u.content.contains(MSG)))
}

/// Whether `req`'s history holds the tool call `id`.
fn has_call(req: &ProviderRequest, id: &str) -> bool {
    req.messages.iter().any(|m| match m {
        Message::Assistant(a) => {
            (a.content.iter()).any(|p| matches!(p, AssistantPart::ToolCall(c) if c.id == id))
        }
        _ => false,
    })
}

/// A member that globs until its cap, every turn.
fn always_capped() -> Script {
    now(|_, n| glob(n))
}

/// A member that globs until its cap, and answers "done" once resumed.
fn capped_then_done() -> Script {
    now(|req, n| if resumed(req) { say("done") } else { glob(n) })
}

/// A member that answers "done" at once.
fn answers() -> Script {
    now(|_, _| say("done"))
}

/// `base` with the fields of `extra` added.
fn with(mut base: Value, extra: &Value) -> Value {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    base
}

/// Main starts the member in the foreground (the Agent call's fields beyond
/// the brief: `spawn`), then sends it each of `sends` (SendMessage's beyond
/// `to` and `message`) in turn, then says "ok".
fn main_resumes(spawn: &Value, sends: &[Value]) -> Script {
    let brief = json!({"description": NAME, "name": NAME, "prompt": "p"});
    let spawn = call("m", "Agent", with(brief, spawn));
    let sends: Vec<AssistantPart> = (sends.iter().enumerate())
        .map(|(i, extra)| {
            let input = with(json!({"to": NAME, "message": MSG}), extra);
            call(&format!("s{i}"), "SendMessage", input)
        })
        .collect();
    now(move |_, n| match n {
        0 => vec![spawn.clone()],
        n if n <= sends.len() => vec![sends[n - 1].clone()],
        _ => say("ok"),
    })
}

/// Main starts the member, then sends it one message.
fn resumes_once() -> Script {
    main_resumes(&json!({}), &[json!({})])
}

/// The member's answers that reached main once `n` have (a minute at most),
/// and an hour more for any that come late.
async fn answers_after(r: &Rig, n: usize) -> Vec<String> {
    let by = Instant::now() + Duration::from_secs(60);
    while member_answers(r).len() < n && Instant::now() < by {
        sleep(Duration::from_millis(100)).await;
    }
    sleep(Duration::from_secs(3600)).await;
    member_answers(r)
}

fn finished(answer: &str) -> bool {
    answer.starts_with(&format!("[Agent \"{NAME}\" finished]"))
}

fn stopped_early(answer: &str) -> bool {
    answer.starts_with(&format!("[Agent \"{NAME}\" stopped early]"))
}

/// Capped, then resumed: the resumed turn's model sees the history its
/// last turn ended with, and its answer reaches main once, as finished.
#[tokio::test(start_paused = true)]
async fn a_capped_member_resumed_goes_on_from_its_history_and_answers_once() {
    let saw = Arc::new(Mutex::new(Vec::new()));
    let seen = saw.clone();
    let member = now(move |req, n| {
        if !resumed(req) {
            return glob(n);
        }
        seen.lock().unwrap().push(has_call(req, "g0"));
        say("done")
    });
    let mut r = Rig::new(resumes_once(), member, resumable(1));
    r.turn("go").await;
    let results = r.tool_results();
    assert!(results[0].1, "capped is an error result: {}", results[0].0);
    assert!(!results[1].1, "the resume is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert!(
        finished(&answers[0]) && answers[0].contains("done"),
        "{answers:?}"
    );
    assert_eq!(*saw.lock().unwrap(), [true], "its old history");
    assert!(r.hub.idle());
}

/// Resumed as many times as one may be, a capped member is refused, and
/// the refusal says why.
#[tokio::test(start_paused = true)]
async fn a_member_resumed_as_often_as_allowed_is_refused_saying_why() {
    let mut r = Rig::new(resumes_once(), always_capped(), resumable(1));
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "the resume ran");
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(&refused, Err(AgentError::ResumesUsedUp { name, resumes: 1 }) if name == NAME),
        "{refused:?}"
    );
}

/// Off (the default), a capped member leaves as today: a message to it is
/// refused as finished, and its result never mentions a resume. On, the
/// same conversation goes on.
#[tokio::test(start_paused = true)]
async fn off_by_default_a_capped_member_is_refused_as_finished_and_on_it_goes_on() {
    for resumes in [0, 1] {
        let mut r = Rig::new(resumes_once(), capped_then_done(), resumable(resumes));
        r.turn("go").await;
        let results = r.tool_results();
        let on = resumes > 0;
        let told = results[0].0.contains("SendMessage");
        assert_eq!(told, on, "resumes {resumes}: {}", results[0].0);
        assert_eq!(results[1].1, !on, "resumes {resumes}: {}", results[1].0);
        if !on {
            let running = vec![MAIN_AGENT.to_string()];
            let finished = AgentError::Finished {
                name: NAME.into(),
                running,
            };
            assert_eq!(results[1].0, finished.to_string());
        }
        assert_eq!(answers_after(&r, 1).await.len(), usize::from(on));
    }
}

/// With resumes on, only a member that stopped at a cap goes on: one that
/// answered left with its history, and a message to it is refused.
#[tokio::test(start_paused = true)]
async fn with_resumes_on_an_answered_member_is_refused_and_a_capped_one_goes_on() {
    for (member, refused) in [(answers(), true), (capped_then_done(), false)] {
        let mut r = Rig::new(resumes_once(), member, resumable(1));
        r.turn("go").await;
        let results = r.tool_results();
        assert_eq!(results[1].1, refused, "{}", results[1].0);
        if refused {
            let finished = AgentError::Finished {
                name: NAME.into(),
                running: vec![MAIN_AGENT.to_string()],
            };
            assert_eq!(results[1].0, finished.to_string());
        }
    }
}

/// A resumed turn capped again comes back as any capped member does: an
/// error result to main (stopped early), exactly once.
#[tokio::test(start_paused = true)]
async fn a_resume_capped_again_reaches_main_once_as_stopped_early() {
    let mut r = Rig::new(resumes_once(), always_capped(), resumable(2));
    r.turn("go").await;
    let answers = answers_after(&r, 1).await;
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert!(stopped_early(&answers[0]), "{answers:?}");
    assert!(r.hub.idle());
}

/// A resume whose budget does not fit what is left of the conversation's
/// is refused with what is left, and counts as no resume: a smaller one
/// goes on.
#[tokio::test(start_paused = true)]
async fn a_resume_whose_budget_does_not_fit_is_refused_with_what_is_left_and_a_smaller_one_runs() {
    let caps = SubagentCaps {
        usd: 0.05,
        budgets: SubagentBudgets::Capped,
        ..resumable(1)
    };
    let sends = [json!({}), json!({"budget": {"usd": 0.01}})];
    let mut r = Rig::new(main_resumes(&json!({}), &sends), capped_then_done(), caps);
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

/// Each resume holds its budget on the conversation's, as a spawn does: once
/// what is left does not hold another, the next resume is refused, and the
/// spend never passed the cap.
#[tokio::test(start_paused = true)]
async fn the_conversations_cap_binds_across_resumes() {
    let caps = SubagentCaps {
        usd: 0.05,
        budgets: SubagentBudgets::Capped,
        ..resumable(3)
    };
    let mut r = Rig::new(resumes_once(), always_capped(), caps);
    let cap = 0.105;
    r.parent.ledger.set_cap(ConversationCap::Usd(cap));
    r.turn("go").await;
    assert!(!r.tool_results()[1].1, "{}", r.tool_results()[1].0);
    assert_eq!(answers_after(&r, 1).await.len(), 1, "the first resume ran");
    // Spent: main's three calls and the member's six; $0.015 left.
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(refused, Err(AgentError::OverBudget { asked, available }) if asked == 0.05 && available < asked),
        "{refused:?}"
    );
    assert!(r.parent.ledger.usd() <= cap, "{}", r.parent.ledger.usd());
}

/// A background member capped after main's turn ended, resumed then (the
/// host, or main's next turn): its answer arrives as a background answer
/// (`submit_answer`), exactly once.
#[tokio::test(start_paused = true)]
async fn a_resume_after_mains_turn_ended_arrives_once_as_a_background_answer() {
    let spawn = call(
        "m",
        "Agent",
        json!({"description": NAME, "name": NAME, "prompt": "p", "run_in_background": true}),
    );
    let main = now(move |_, n| match n {
        0 => vec![spawn.clone()],
        _ => say("ok"),
    });
    let mut r = Rig::new(main, capped_then_done(), resumable(1));
    r.turn("go").await;
    let first = answers_after(&r, 1).await;
    assert!(first.len() == 1 && stopped_early(&first[0]), "{first:?}");
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    let answers = answers_after(&r, 2).await;
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert!(
        finished(&answers[1]) && answers[1].contains("done"),
        "{answers:?}"
    );
    assert!(r.hub.idle());
}
