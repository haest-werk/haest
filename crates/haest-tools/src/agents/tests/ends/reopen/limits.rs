//! What a message to an ended member meets at the edges of keeping it
//! (T144 review F5, F6): a member pushed out by newer ones says so, and
//! what reaches a member that is not kept as it ends is told, not lost.

use std::{sync::Arc, time::Duration};

use haest_core::caps::SubagentCaps;
use tokio::{sync::Notify, time::sleep};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        lifecycle::Lifecycle,
        support::{Rig, agent, now, say},
    },
    MSG, NAME, answers, answers_after, reopenable, reopenable_no_wake, starts_in_background,
};
use crate::agents::{
    AgentDirectory, AgentError, AgentRef, MAIN_AGENT, SpawnInput, members::KEPT_MAX,
};

/// More members ended than are kept at once: the oldest is told "let go",
/// not "finished", since main read that it could be resumed; the newest is
/// still resumable.
#[tokio::test(start_paused = true)]
async fn a_member_pushed_out_by_newer_ones_is_let_go_not_finished() {
    let caps = SubagentCaps {
        max_concurrent: 4,
        ..reopenable(1)
    };
    let r = Rig::new(now(|_, _| say("ok")), answers(), caps);
    let names: Vec<String> = (0..=KEPT_MAX).map(|i| format!("m{i}")).collect();
    for name in &names {
        let input = SpawnInput {
            name: Some(name.clone()),
            ..SpawnInput::new("p").with_description(name)
        };
        let out = r
            .hub
            .spawn(&AgentRef::main(), input, &CancellationToken::new())
            .await;
        assert!(out.is_ok(), "{out:?}");
    }
    let oldest = r.deliver(agent(MAIN_AGENT), &names[0], MSG);
    let let_go = AgentError::LetGo {
        name: names[0].clone(),
        max: KEPT_MAX,
    };
    assert_eq!(oldest, Err(let_go));
    let newest = r.deliver(agent(MAIN_AGENT), &names[KEPT_MAX], MSG);
    assert!(newest.is_ok(), "{newest:?}");
}

/// What reaches a member as its last allowed resume ends.
const LATE: &str = "and also this";

/// A message that reaches a member as its turn ends, when it is then not
/// kept (resumed as often as it may be), is told with its answer as unread,
/// not refused and not lost.
#[tokio::test(start_paused = true)]
async fn a_message_as_an_unkept_member_ends_is_told_with_its_answer() {
    let ends = Arc::new(Notify::new());
    let l = Arc::new(Lifecycle {
        end_wait: Some(ends.clone()),
        ..Lifecycle::default()
    });
    let mut r = Rig::with_lifecycle(starts_in_background(), answers(), reopenable_no_wake(1), l);
    r.turn("go").await;
    sleep(Duration::from_secs(60)).await;
    ends.notify_one();
    assert_eq!(answers_after(&r, 1).await.len(), 1);
    assert!(r.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
    // The one resume ends its turn; the host's end waits.
    sleep(Duration::from_secs(60)).await;
    let late = r.deliver(agent(MAIN_AGENT), NAME, LATE);
    assert!(late.is_ok(), "queued, not refused: {late:?}");
    ends.notify_one();
    let all = answers_after(&r, 2).await;
    assert!(all.len() == 2 && all[1].contains(LATE), "{all:?}");
    // And it is not kept: no resume is left.
    let again = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(again, Err(AgentError::ResumesUsedUp { .. })),
        "{again:?}"
    );
}
