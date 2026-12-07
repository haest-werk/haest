//! Which members are kept to be resumed, and what a resume that cannot
//! start leaves: off with the default settings; a durable member is kept
//! and goes on outside any durable run; a start the host refuses or panics
//! in leaves it kept, its resume unused.

use std::sync::Arc;

use haest_core::{
    Message,
    caps::SubagentCaps,
    run::{MemoryRunStore, RunKey, RunStore},
};

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Rig, Script, agent, now, say},
    },
    MSG, NAME, answers_after, capped_then_done, finished, glob, resumable, resumes_once,
};
use crate::agents::{AgentError, AgentRef, MAIN_AGENT};

/// With the default settings a capped member is not kept: its result
/// invites no message at all (no resume, no SendMessage, and not the
/// person's "post a message" either), SendMessage reads as it always did,
/// and a message to the member is refused as finished.
#[tokio::test(start_paused = true)]
async fn with_the_default_settings_a_capped_member_is_not_resumable_and_its_result_invites_no_message()
 {
    let caps = SubagentCaps {
        steps: 3,
        ..SubagentCaps::default()
    };
    let mut r = Rig::new(resumes_once(), capped_then_done(), caps);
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
/// kept, and its resume goes on in this process outside any durable run:
/// its own run holds its first turn only, ended, and no run is started for
/// the resume. Its answer reaches main once.
#[tokio::test(start_paused = true)]
async fn a_durable_member_is_resumed_outside_any_durable_run() {
    let store = MemoryRunStore::new();
    let mut r = Rig::new(resumes_once(), capped_then_done(), resumable(1));
    let runs = store.clone();
    r.adjust(move |d| d.with_run_store(runs.clone()));
    let turn = RunKey::new("s1/1");
    r.main
        .run_durable(&turn, "go", &mut r.events)
        .await
        .unwrap();
    let results = r.tool_results();
    assert!(!results[1].1, "the resume is refused: {}", results[1].0);
    let answers = answers_after(&r, 1).await;
    assert!(answers.len() == 1 && finished(&answers[0]), "{answers:?}");
    let own = turn.child(NAME);
    assert_eq!(store.keys(), [turn, own.clone()], "no run for the resume");
    let lines = store.lines(&own);
    assert!(
        lines.iter().all(|l| !l.contains(MSG)),
        "the resume is in its run"
    );
    let run = store.load(&own).await.unwrap();
    assert!(run.and_then(|r| r.end).is_some(), "its capped turn ended");
}

/// The second message to the member, after [`MSG`]'s resume was refused.
/// No note haest writes says it (a threshold note says "carry on").
const AGAIN: &str = "keep digging";

/// What the member says once [`AGAIN`] resumes it: "done"; until then it
/// globs to its cap.
fn done_when_told_again() -> Script {
    now(|req, n| {
        let told = (req.messages.iter())
            .any(|m| matches!(m, Message::User(u) if u.content.contains(AGAIN)));
        if told { say("done") } else { glob(n) }
    })
}

/// A resume whose start the host refuses, or panics in, leaves the member
/// kept as it was: its sender reads why, as a background answer, the
/// resume is not used up (the one allowed still goes on), and the member
/// never ran on the refused message.
#[tokio::test(start_paused = true)]
async fn a_resume_the_host_refuses_or_panics_on_stays_kept_unused_and_its_sender_reads_why() {
    let cases = [
        (Some(MSG), None, format!("no {MSG} here")),
        (None, Some(MSG), "a host bug".to_string()),
    ];
    for (refuse, panic, why) in cases {
        let l = Arc::new(Lifecycle {
            refuse,
            panic,
            on_prompt: true,
            ..Lifecycle::default()
        });
        let mut r = Rig::with_lifecycle(resumes_once(), done_when_told_again(), resumable(1), l);
        r.turn("go").await;
        let results = r.tool_results();
        assert!(!results[1].1, "accepted before its start: {}", results[1].0);
        let told = answers_after(&r, 1).await;
        let not = format!("[Agent \"{NAME}\" could not be resumed]");
        assert!(
            told.len() == 1 && told[0].starts_with(&not) && told[0].contains(&why),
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
        assert_eq!(calls, 4, "three to its cap, one resumed: none on {MSG}");
    }
}
