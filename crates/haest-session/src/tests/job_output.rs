//! A background job's output is live: whoever is connected gets it, and
//! the stream never keeps it, so a chatty job pushes nothing out.

use haest_wire::{Level, Outbound};

use crate::{Body, Hub, HubOptions};

#[tokio::test]
async fn job_output_reaches_a_live_peer_and_pushes_nothing_out_of_the_ring() {
    let hub = Hub::new_with_options(
        "s1",
        HubOptions {
            ring: 2,
            buffer: 64,
        },
    );
    hub.notice(Level::Info, "the last turn's line");
    hub.notice(Level::Info, "and its end");
    let mut live = hub.subscribe(hub.last_seq());
    for n in 0..20 {
        let text = format!("line {n}\n");
        hub.publish(
            haest_wire::Path::main(),
            Outbound::JobOutput {
                job: "b1".into(),
                text,
            },
        );
    }

    let first = live.recv().await.unwrap();
    assert!(
        matches!(&first.body, Body::Wire(Outbound::JobOutput { .. })),
        "{first:?}"
    );
    let mut late = hub.subscribe(0);
    let kept = late.recv().await.unwrap();
    assert!(
        matches!(&kept.body, Body::Wire(Outbound::Notice { text, .. }) if text == "the last turn's line"),
        "the last turn's frames are still there, with no gap: {kept:?}"
    );
}
