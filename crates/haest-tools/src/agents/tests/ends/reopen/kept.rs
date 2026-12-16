//! Which members are kept to be reopened, and what a reopen that cannot
//! start leaves: nothing is kept with resumes off (`subagent_resumes = 0`); a durable member is kept
//! and goes on outside any durable run; a start the host refuses or panics
//! in leaves it kept, its reopen unused.

use std::{sync::Arc, time::Duration};

use haest_core::{
    caps::SubagentCaps,
    run::{MemoryRunStore, RunKey, RunStore},
};
use tokio::time::sleep;

use super::{
    super::super::{
        lifecycle::{Lifecycle, Step},
        support::{Rig, Script, agent, answer_of, now, say},
    },
    MSG, NAME, answers_after, capped_then_done, finished, glob, reopenable, reopenable_no_wake,
    reopens_once, starts_in_background, told,
};
use crate::agents::{AgentError, AgentRef, Ending, MAIN_AGENT};

/// With resumes off (`subagent_resumes = 0`; 8 is the default since T146) a
/// capped member is not kept: its result invites no message at all (no
/// resume, no SendMessage, and not the person's "post a message" either),
/// SendMessage reads as it always did, and a message to the member is
/// refused as finished.
#[tokio::test(start_paused = true)]
async fn with_resumes_off_a_capped_member_is_not_resumable_and_its_result_invites_no_message() {
    let caps = SubagentCaps {
        steps: 3,
        resumes: 0,
        ..SubagentCaps::default()
    };
    let mut r = Rig::new(reopens_once(), capped_then_done(), caps);
    r.turn("go").await;
    let results = r.tool_results();
    assert!(results[0].1, "capped is an error result: {}", results[0].0);
    let capped = results[0].0.to_lowercase();
    assert!(
        !capped.contains("resum") && !capped.contains("message"),
        "{}",
        results[0].0
    );
    let refused = AgentError::Finished {
        name: NAME.into(),
        running: vec![MAIN_AGENT.to_string()],
    };
    assert_eq!(results[1], (refused.to_string(), true));
    assert!(answers_after(&r, 1).await.is_empty());
    let send = r.hub.tools_for(&AgentRef::main())[1].clone();
    assert!(send.parameters()["properties"].get("budget").is_none());
    assert!(
        !send.description().contains("resum"),
        "{}",
        send.description()
    );
}

/// A durable member (main's turn a durable run) that stopped at a cap is
/// kept, and its reopen goes on in this process outside any durable run:
/// its own run holds its first turn only, ended, and no run is started for
/// the reopen. Its answer reaches main once.
#[tokio::test(start_paused = true)]
async fn a_durable_member_is_reopened_outside_any_durable_run() {
    let store = MemoryRunStore::new();
    let mut r = Rig::new(reopens_once(), capped_then_done(), reopenable(1));
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    r.main
        .run_durable(&turn, "go", &mut r.events)
        .await
        .unwrap();
    let results = r.tool_results();
    assert!(!results[1].1, "the reopen is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert!(answers.len() == 1 && finished(&answers[0]), "{answers:?}");
    let own = turn.child(NAME);
    assert_eq!(store.keys(), [turn, own.clone()], "no run for the reopen");
    let lines = store.lines(&own);
    assert!(
        lines.iter().all(|l| !l.contains(MSG)),
        "the reopen is in its run"
    );
    let run = store.load(&own).await.unwrap();
    assert!(run.and_then(|r| r.end).is_some(), "its capped turn ended");
}

/// A durable background member's first answer, owed to main till it takes
/// it in, stays the one owed when a reopen answers again: once main takes
/// in the first, its call is noted handed, so a resume after a restart
/// never hands it back twice.
#[tokio::test(start_paused = true)]
async fn a_reopens_answer_never_takes_the_place_of_a_durable_answer_owed() {
    let store = MemoryRunStore::new();
    let mut r = Rig::new(
        starts_in_background(),
        capped_then_done(),
        reopenable_no_wake(1),
    );
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    let main = r.main.run_durable(&turn, "go", &mut r.events).await;
    assert!(main.is_ok(), "{main:?}");
    let first = answers_after(&r, 1).await;
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && finished(&all[1]), "{all:?}");
    let handed = || {
        let lines = store.lines(&turn);
        lines
            .iter()
            .filter(|l| l.contains("\"agent\":\"handed\""))
            .count()
    };
    assert_eq!(handed(), 0, "not taken in yet");
    r.hub.taken_in(&first[0]);
    for _ in 0..50 {
        if handed() > 0 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(handed(), 1, "the first answer, taken in");
}

/// The second message to the member, after [`MSG`]'s reopen was refused.
/// No note haest writes says it (a threshold note says "carry on").
pub(super) const AGAIN: &str = "keep digging";

/// What the member says once [`AGAIN`] reopens it: "done"; until then it
/// globs to its cap.
pub(super) fn done_when_told_again() -> Script {
    now(|req, n| {
        if told(req, AGAIN) {
            say("done")
        } else {
            glob(n)
        }
    })
}

/// The host's steps, a start `S` and an end `E` each, in order.
pub(super) fn shape(l: &Lifecycle) -> String {
    let steps = l.steps().into_iter().map(|s| match s {
        Step::Start { .. } => 'S',
        Step::End { .. } => 'E',
    });
    steps.collect()
}

/// A reopen whose start the host refuses, or panics in, or whose agent
/// panics while it is built (a host callback), leaves the member kept as
/// it was: its sender reads why, as a background answer, the reopen is not
/// used up (the one allowed still goes on), and the member never ran on the
/// refused message. A run the host started hears its end, as crashed,
/// before the next start.
#[tokio::test(start_paused = true)]
async fn a_reopen_the_host_refuses_or_panics_on_stays_kept_unused_and_its_sender_reads_why() {
    let cases = [
        (Some(MSG), None, None, format!("no {MSG} here")),
        (None, Some(MSG), None, "a host bug".to_string()),
        (None, None, Some(MSG), "a host bug".to_string()),
    ];
    for (refuse, panic, panic_build, why) in cases {
        let l = Arc::new(Lifecycle {
            refuse,
            panic,
            panic_build,
            on_prompt: true,
            ..Lifecycle::default()
        });
        let caps = reopenable_no_wake(1);
        let mut r = Rig::with_lifecycle(reopens_once(), done_when_told_again(), caps, l.clone());
        r.turn("go").await;
        let results = r.tool_results();
        assert!(!results[1].1, "accepted before its start: {}", results[1].0);
        let told = answers_after(&r, 1).await;
        let not = answer_of(&told[0], NAME, "failed").map(|n| n.result);
        assert!(
            told.len() == 1 && not.flatten().is_some_and(|r| r.contains(&why)),
            "{told:?}"
        );
        assert!(r.hub.running().is_empty() && r.hub.idle());
        let said = r.deliver(agent(MAIN_AGENT), NAME, AGAIN);
        assert!(said.is_ok(), "{said:?}");
        let answers = answers_after(&r, 2).await;
        assert_eq!(answers.len(), 2, "{answers:?}");
        assert!(
            finished(&answers[1]) && answers[1].contains("done"),
            "{answers:?}"
        );
        let calls = r.parent.provider.sub_tools.lock().unwrap().len();
        assert_eq!(calls, 4, "three to its cap, one reopened: none on {MSG}");
        let built = panic_build.is_some();
        let want = if built { "SESESE" } else { "SESSE" };
        assert_eq!(shape(&l), want, "{why}");
        if built {
            let crashed = &l.ends()[1].ending;
            assert!(
                matches!(crashed, Ending::Crashed(w) if w.contains(&why)),
                "{crashed:?}"
            );
        }
    }
}
