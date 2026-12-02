//! A peer moves where the conversation compacts, for this process: the
//! status reports the new mark, 0 gives the settings' mark back, and a mark
//! at or past the whole window is refused with nothing changed.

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
        .control(Control::SetIdleCompact(true))
        .await
        .unwrap();
    session.close().await;
}
