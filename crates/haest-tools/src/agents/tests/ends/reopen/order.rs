//! The order a reopen keeps with the host and with other messages: the
//! host hears a turn's end before the member is started again; a message
//! that reaches it while its reopen's start runs is read by that reopen,
//! or, when the host refuses that start, by the next one.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{sync::Notify, time::sleep};

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Rig, agent, answer_of, now, say},
    },
    MSG, NAME, always_capped, answers_after, finished, glob,
    kept::{AGAIN, shape},
    reopenable, reopenable_no_wake, starts_in_background, stopped_early, told,
};
use crate::agents::{AgentError, MAIN_AGENT};

/// The host hears a member's end before a reopen starts it again: main's
/// message while the host's end of its capped turn still runs is queued,
/// never refused, and resumes the member once it is kept (T144 F11), the
/// resumed turn reading it. The host's steps never overlap: start, end,
/// start, end.
#[tokio::test(start_paused = true)]
async fn a_reopen_starts_only_once_the_host_heard_the_capped_turns_end() {
    let ends = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        end_wait: Some(ends.clone()),
        ..Lifecycle::default()
    });
    let main = starts_in_background();
    let member = now(|req, n| {
        if told(req, EARLY) {
            say("done with it")
        } else {
            glob(n)
        }
    });
    let mut r = Rig::with_lifecycle(main, member, reopenable(1), l.clone());
    r.turn("go").await;
    // The member stops at its cap; the host's end of that turn waits.
    sleep(Duration::from_secs(60)).await;
    assert_eq!(shape(&l), "S");
    let early = r.deliver(agent(MAIN_AGENT), NAME, EARLY);
    assert!(early.is_ok(), "queued, not refused: {early:?}");
    ends.notify_one();
    let first = answers_after(&r, 1).await;
    assert!(first.len() == 1 && stopped_early(&first[0]), "{first:?}");
    // The resume starts after the end was heard, and ends the same way.
    sleep(Duration::from_secs(60)).await;
    ends.notify_one();
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && finished(&all[1]), "{all:?}");
    assert!(all[1].contains("done with it"), "{all:?}");
    assert_eq!(shape(&l), "SESE");
}

/// A message that reaches a member as its turn ends.
const EARLY: &str = "one more thing";

/// What reaches the member while a reopen's start runs.
const LATE: &str = "and also this";

/// A message that reaches a member while its reopen's start runs is kept
/// with it when the host refuses that start, and the next reopen reads it.
#[tokio::test(start_paused = true)]
async fn a_message_while_a_refused_reopen_started_reaches_the_next_reopen() {
    let starts = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        refuse: Some(MSG),
        on_prompt: true,
        wait: Some(starts.clone()),
        ..Lifecycle::default()
    });
    let saw = Arc::new(Mutex::new(false));
    let seen = saw.clone();
    let member = now(move |req, n| {
        if !told(req, AGAIN) {
            return glob(n);
        }
        *seen.lock().unwrap() |= told(req, LATE);
        say("done")
    });
    let mut r = Rig::with_lifecycle(starts_in_background(), member, reopenable_no_wake(1), l);
    // The spawn's start.
    starts.notify_one();
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    // Its start waits; a message reaches it meanwhile; the start is refused.
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    sleep(Duration::from_secs(1)).await;
    let late = r.deliver(agent(MAIN_AGENT), NAME, LATE);
    assert!(
        late.as_ref().is_ok_and(|s| s.starts_with("Delivered")),
        "{late:?}"
    );
    starts.notify_one();
    let told_main = answers_after(&r, 2).await;
    let not = answer_of(&told_main[1], NAME, "failed");
    assert!(
        not.is_some_and(|n| n.summary.ends_with("could not be resumed")),
        "{told_main:?}"
    );
    // The next reopen starts at once.
    starts.notify_one();
    assert!(r.deliver(agent(MAIN_AGENT), NAME, AGAIN).is_ok());
    let all = answers_after(&r, 3).await;
    assert!(all.len() == 3 && finished(&all[2]), "{all:?}");
    assert!(
        *saw.lock().unwrap(),
        "the reopen never read {LATE:?}: {all:?}"
    );
}

/// A reopen still running when the conversation is cleared (`/clear`:
/// `clear_kept`) is not kept again when it stops at a cap after the clear:
/// main no longer knows it, so a message to it is refused as finished.
#[tokio::test(start_paused = true)]
async fn a_reopen_running_at_a_clear_is_not_kept_after_it() {
    let starts = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        wait: Some(starts.clone()),
        ..Lifecycle::default()
    });
    let main = starts_in_background();
    let mut r = Rig::with_lifecycle(main, always_capped(), reopenable_no_wake(2), l);
    // The spawn's start.
    starts.notify_one();
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    // Its reopen's start waits; the conversation is cleared meanwhile.
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    sleep(Duration::from_secs(1)).await;
    r.hub.clear_kept();
    starts.notify_one();
    let all = answers_after(&r, 2).await;
    let capped_again = stopped_early(&all[1]) && !all[1].contains("can be resumed");
    assert!(capped_again, "{all:?}");
    let finished_now = AgentError::Finished {
        name: NAME.into(),
        running: vec![MAIN_AGENT.to_string()],
    };
    assert_eq!(r.deliver(agent(MAIN_AGENT), NAME, MSG), Err(finished_now));
}

/// A second message that reaches a member while its reopen's start runs is
/// delivered, never refused, and the reopened turn reads it once the
/// host's start returns: the member started once for the reopen.
#[tokio::test(start_paused = true)]
async fn a_message_while_a_reopen_starts_reaches_that_reopen() {
    let starts = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        wait: Some(starts.clone()),
        ..Lifecycle::default()
    });
    let saw = Arc::new(Mutex::new(false));
    let seen = saw.clone();
    // Reopened, it globs until it reads AGAIN, then answers.
    let member = now(move |req, n| {
        let read = told(req, MSG) && told(req, AGAIN);
        *seen.lock().unwrap() |= read;
        if read { say("done") } else { glob(n) }
    });
    let main = starts_in_background();
    let mut r = Rig::with_lifecycle(main, member, reopenable_no_wake(1), l.clone());
    // The spawn's start.
    starts.notify_one();
    r.turn("go").await;
    assert_eq!(answers_after(&r, 1).await.len(), 1, "capped");
    // Its reopen's start waits; a second message reaches it meanwhile.
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    sleep(Duration::from_secs(1)).await;
    let again = r.deliver(agent(MAIN_AGENT), NAME, AGAIN);
    assert!(
        again.as_ref().is_ok_and(|s| s.starts_with("Delivered")),
        "{again:?}"
    );
    starts.notify_one();
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && finished(&all[1]), "{all:?}");
    assert!(
        *saw.lock().unwrap(),
        "the reopen never read {AGAIN:?}: {all:?}"
    );
    assert_eq!(shape(&l), "SESE");
}
