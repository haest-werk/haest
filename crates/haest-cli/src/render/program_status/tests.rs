//! What the terminal reads: the bytes of each report and of the way out
//! ([`encoding`]), which terminal takes which ([`terminals`]), and what a
//! whole turn reports through the renderer ([`turns`]). Read back with the
//! binary's tests' own OSC parser.

use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use super::*;

mod encoding;
#[path = "../../../tests/support/osc.rs"]
mod osc;
mod terminals;
mod turns;

use self::osc::{Report, bars, msgs, oscs, reports, states};

/// The terminal a set of environment variables describes.
fn target(vars: &[(&str, &str)]) -> Option<Target> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Target::of(|name| vars.get(name).cloned())
}

/// A terminal outside tmux that draws the bar.
fn ghostty() -> Target {
    target(&[
        ("TERM_PROGRAM", "ghostty"),
        ("TERM_PROGRAM_VERSION", "1.2.3"),
    ])
    .unwrap()
}

/// tmux 3.8's pane `%12`.
fn tmux_pane() -> Target {
    target(&[
        ("TMUX", "/tmp/tmux-501/default,1234,0"),
        ("TMUX_PANE", "%12"),
        ("TERM_PROGRAM", "tmux"),
        ("TERM_PROGRAM_VERSION", "3.8"),
    ])
    .unwrap()
}

/// An approval waiting, for `Bash`.
fn approval() -> Status {
    Status::Blocked(Asked {
        kind: AskKind::Permission,
        tool: Some("Bash".into()),
    })
}

/// stderr as the test sees it: for each write, whether the frame the pane
/// was drawing as the report began had ended.
#[derive(Clone, Default)]
struct AfterTheFrame {
    ended: Arc<AtomicBool>,
    writes: Arc<Mutex<Vec<bool>>>,
}

impl Write for AfterTheFrame {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let ended = self.ended.load(Ordering::SeqCst);
        self.writes.lock().unwrap().push(ended);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A report goes to the same terminal as the pane's frames, from another
/// thread: one made while the pane draws a frame waits for that frame's
/// end, so it never lands inside one's escape sequence. The pane here
/// holds its frame until the report is done or a second has passed: a
/// report that does not wait is written while the frame is still drawn
/// (unless it takes that second to get there), and one that waits is
/// written after.
#[test]
fn a_report_waits_for_the_frame_the_pane_draws() {
    let err = AfterTheFrame::default();
    let (held_tx, held) = mpsc::channel();
    let (done, done_rx) = mpsc::channel::<()>();
    let ended = Arc::clone(&err.ended);
    let pane = std::thread::spawn(move || {
        let frame = crate::tui::between_frames();
        held_tx.send(()).unwrap();
        let _ = done_rx.recv_timeout(Duration::from_secs(1));
        ended.store(true, Ordering::SeqCst);
        drop(frame);
    });
    held.recv().unwrap();
    let mut r =
        Renderer::new(Vec::new(), err.clone(), false, true).with_program_status(Some(ghostty()));
    r.report(approval());
    let _ = done.send(());
    pane.join().unwrap();
    let writes = err.writes.lock().unwrap().clone();
    assert!(!writes.is_empty(), "nothing reported");
    assert!(writes.iter().all(|&ended| ended), "{writes:?}");
}
