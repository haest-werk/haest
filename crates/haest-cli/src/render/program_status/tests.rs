//! What the terminal reads: the bytes of each report and of the way out
//! ([`encoding`]), which terminal takes which ([`terminals`]), and what a
//! whole turn reports through the renderer ([`turns`]). Read back with the
//! binary's tests' own OSC parser.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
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

/// stderr as the test sees it: for each write, whether the pane's frames
/// were held off meanwhile.
#[derive(Clone, Default)]
struct BetweenFrames(Arc<Mutex<Vec<bool>>>);

impl Write for BetweenFrames {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let held = crate::tui::frames_held_off();
        self.0.lock().unwrap().push(held);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A report goes to the same terminal as the pane's frames, from another
/// thread: it is written with the pane's frames held off, so it lands
/// between two of them, never inside one's escape sequence.
#[test]
fn a_report_is_written_between_the_panes_frames() {
    let err = BetweenFrames::default();
    let mut r =
        Renderer::new(Vec::new(), err.clone(), false, true).with_program_status(Some(ghostty()));
    r.report(approval());
    r.exit_status(Exit::Quit);
    let writes = err.0.lock().unwrap().clone();
    assert!(!writes.is_empty(), "nothing reported");
    assert!(writes.iter().all(|&held| held), "{writes:?}");
}
