//! The key at the end of the activity row while a turn runs.

use super::*;
use crate::render::{QUIT, STOP};

/// Once the first Ctrl+C asked the turn to stop, the pane's activity row
/// says what a second one does: it quits. The next turn's row says how to
/// stop it again.
#[test]
fn once_a_stop_is_asked_the_row_says_a_second_ctrl_c_quits() {
    let mut app = app(80, 10);
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, false);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    renderer.frame(&loop_frame(1, start), Instant::now());
    let mut row = |app: &mut App<TestBackend>| {
        while let Ok(handoff) = handoffs.try_recv() {
            app.receive(handoff).unwrap();
        }
        app.draw(Instant::now()).unwrap();
        let pane = pane(app);
        let running = pane.lines().find(|l| l.contains("Bash")).unwrap();
        running.trim_end().to_owned()
    };
    let running = row(&mut app);
    assert!(running.ends_with(STOP), "{running}");
    renderer.stopping(true);
    let stopping = row(&mut app);
    assert!(stopping.ends_with(QUIT), "{stopping}");
    renderer.stopping(false);
    let again = row(&mut app);
    assert!(again.ends_with(STOP), "{again}");
}
