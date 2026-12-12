//! A message that reaches a member in the window between its turn's end and
//! its keeping (the host's end is still being heard): main's resumes it as
//! one a moment later would, a peer's is refused as one a moment later is
//! (only main resumes, D95), and a member that ends across a /clear is not
//! kept into the new conversation (T144 review F11-F13).

use std::{sync::Arc, time::Duration};

use haest_core::caps::SubagentCaps;
use tokio::{sync::Notify, time::sleep};

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Rig, agent},
    },
    MSG, NAME, answers, answers_after, reopenable, reopenable_no_wake, starts_in_background,
};
use crate::agents::{AgentError, MAIN_AGENT};

/// A rig whose host's end of a member's turn waits on the returned
/// notifier: the member's keeping waits behind it.
fn waiting_end(caps: SubagentCaps) -> (Rig, Arc<Notify>) {
    let ends = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        end_wait: Some(ends.clone()),
        ..Lifecycle::default()
    });
    let r = Rig::with_lifecycle(starts_in_background(), answers(), caps, l);
    (r, ends)
}

/// Main's message in the window is told "Delivered", so it must then resume
/// the member, as it would a moment later: nothing else ever would.
#[tokio::test(start_paused = true)]
async fn mains_message_as_a_member_ends_resumes_it() {
    let (mut r, ends) = waiting_end(reopenable(2));
    r.turn("go").await;
    sleep(Duration::from_secs(60)).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    ends.notify_one();
    // The resume's own run ends the same way.
    sleep(Duration::from_secs(60)).await;
    ends.notify_one();
    let all = answers_after(&r, 2).await;
    assert_eq!(all.len(), 2, "told Delivered, never resumed: {all:?}");
}

/// A second message from main in the window is read by the resumed turn,
/// not lost and not a second resume.
#[tokio::test(start_paused = true)]
async fn a_second_message_in_the_window_rides_with_the_resume() {
    let (mut r, ends) = waiting_end(reopenable_no_wake(3));
    r.turn("go").await;
    sleep(Duration::from_secs(60)).await;
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    assert!(r.deliver(agent(MAIN_AGENT), NAME, "and this").is_ok());
    ends.notify_one();
    sleep(Duration::from_secs(60)).await;
    ends.notify_one();
    let all = answers_after(&r, 2).await;
    assert_eq!(all.len(), 2, "{all:?}");
    // One resume was used, not two.
    sleep(Duration::from_secs(60)).await;
    ends.notify_one();
    let third = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(third.is_ok(), "{third:?}");
}

/// A peer's message in the window is refused as it is a moment later.
#[tokio::test(start_paused = true)]
async fn a_peers_message_as_a_member_ends_is_refused() {
    let (mut r, _ends) = waiting_end(reopenable(2));
    r.turn("go").await;
    sleep(Duration::from_secs(60)).await;
    let said = r.deliver(agent("someone-else"), NAME, MSG);
    assert!(
        matches!(said, Err(AgentError::Refused(_))),
        "a peer got through: {said:?}"
    );
}

/// /clear while a member's end is still being heard: it belongs to the old
/// conversation and is not kept into the new one.
#[tokio::test(start_paused = true)]
async fn a_member_ending_across_a_clear_is_not_kept() {
    let (mut r, ends) = waiting_end(reopenable(2));
    r.turn("go").await;
    sleep(Duration::from_secs(60)).await;
    r.hub.clear_kept();
    ends.notify_one();
    sleep(Duration::from_secs(60)).await;
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_err(), "kept into the new conversation: {said:?}");
}
