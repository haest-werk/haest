//! What waits for a turn, as a snapshot counts it (`Snapshot::queued`):
//! what a host that holds the session would drop by closing it; and of
//! that, the inputs sent for a turn (`Snapshot::inputs`).

use super::*;
use crate::SessionHandle;

/// What a snapshot of `session` says waits, and of that, the inputs sent.
async fn queued(session: &SessionHandle<Agent>) -> (usize, usize) {
    let now = session.snapshot().await.unwrap();
    (now.queued, now.inputs)
}

/// Under a hold, another program's input and the conversation's unread
/// steering (`Driven::waiting`: what came for a turn nobody asked for) both
/// wait, and both are counted, the input apart as well; once they ran,
/// nothing is.
#[tokio::test]
async fn what_waits_under_a_hold_is_counted_whoever_sent_it() {
    let model = answers(&["took the steer", "took the input"]);
    let agent = agent(&model, Tools::new());
    let control = agent.control();
    let session = start(agent, hub());
    let hold = session.hold().await.unwrap();
    assert_eq!(queued(&session).await, (0, 0), "nothing yet");
    control.steer("a job ended");
    assert_eq!(queued(&session).await, (1, 0), "an arrival, no input");
    let sent = session
        .send_input(Input::agent("a peer says hello"))
        .unwrap();
    assert_eq!(queued(&session).await, (2, 1), "the steer and the input");
    drop(hold);
    let _ = sent.await.unwrap();
    session.idle().await;
    assert_eq!(model.requests().len(), 2, "a turn for each");
    assert_eq!(queued(&session).await, (0, 0), "all of it ran");
    session.close().await;
}
