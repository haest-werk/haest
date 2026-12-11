//! A message from before the terminal followed the stream (`haest attach`'s
//! first frame, from a `history` reply): drawn as its event is, while no
//! turn runs for it.

use super::*;

/// Drawn the same as the event going by, but the renderer does not take a
/// turn to be running: no spinner, terminal status or pane row says one
/// works, where the same events going by leave one working.
#[test]
fn an_earlier_message_is_drawn_as_it_went_by_and_runs_no_turn() {
    let mut message = AssistantMessage::start("p", "m");
    message.content.push(haest::AssistantPart::Text {
        text: "the answer".into(),
    });
    let evs = [LoopEvent::Assistant { message }, read_result(false)];
    let drawn = |earlier: bool| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let running = {
            let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
            for ev in &evs {
                if earlier {
                    r.earlier(ev);
                } else {
                    r.event(ev, Instant::now());
                }
            }
            r.status.phase().is_some()
        };
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (text(out), text(err), running)
    };
    let (out, err, running) = drawn(true);
    assert!(
        out.contains("the answer") && err.contains("src/a.rs"),
        "{out}{err}"
    );
    assert!(!running, "a turn runs for a message from before");
    let (live_out, live_err, live_running) = drawn(false);
    assert_eq!((out, err), (live_out, live_err));
    assert!(
        live_running,
        "the same events going by leave a turn working"
    );
}
