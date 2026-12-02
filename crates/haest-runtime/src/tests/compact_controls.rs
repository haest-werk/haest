//! What a peer reads in the status and changes for this process: where the
//! conversation compacts (the new mark reported, 0 the settings' again, a
//! mark at or past the whole window refused with nothing changed), and
//! whether plan mode is on.

use std::sync::Arc;

use haest_core::fs::MemFs;
use haest_session::{Control, Hub, start};

use super::{Gateway, hardcoded, session::built};

#[tokio::test]
async fn a_peer_s_share_moves_the_compaction_mark_and_zero_gives_it_back() {
    let fs = Arc::new(MemFs::new());
    let hub = Hub::new("s1");
    let rt = built(&fs, hardcoded(), Gateway::default(), &hub).await;
    let session = start(rt, hub);
    let at = async || session.snapshot().await.unwrap().compact_at;

    let before = at().await;
    let window = session.snapshot().await.unwrap().window.unwrap();
    session
        .control(Control::SetCompactPercent(50))
        .await
        .unwrap();
    assert_eq!(at().await, Some(window / 2), "half of {window}");

    let refused = session.control(Control::SetCompactPercent(100)).await;
    assert!(refused.is_err(), "the whole window is no mark");
    assert_eq!(at().await, Some(window / 2), "a refusal changes nothing");

    session
        .control(Control::SetCompactPercent(0))
        .await
        .unwrap();
    assert_eq!(at().await, before, "the settings' mark again");

    session
        .control(Control::SetIdleCompact(Some(true)))
        .await
        .unwrap();
    session.close().await;
}

/// Plan mode on, however it was switched, is in the status; off, it is not.
#[tokio::test]
async fn the_status_says_when_plan_mode_is_on() {
    let fs = Arc::new(MemFs::new());
    let hub = Hub::new("s1");
    let rt = built(&fs, hardcoded(), Gateway::default(), &hub).await;
    let session = start(rt, hub);
    let planning = async || session.snapshot().await.unwrap().plan_mode;

    assert!(!planning().await);
    let switch = |args: &'static str| {
        session.with(move |rt| Box::pin(async move { rt.command("plan", args).await }))
    };
    switch("").await.unwrap();
    assert!(planning().await, "on");
    switch("off").await.unwrap();
    assert!(!planning().await, "off");
    session.close().await;
}
