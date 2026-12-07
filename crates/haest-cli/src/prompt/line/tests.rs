use std::{sync::mpsc, time::Duration};

use rustyline::ExternalPrinter;

use super::*;

/// A printer that hands on what it is given to print.
struct Recording(mpsc::Sender<String>);

impl ExternalPrinter for Recording {
    fn print(&mut self, msg: String) -> rustyline::Result<()> {
        let _ = self.0.send(msg);
        Ok(())
    }
}

/// A line sent the moment the prompt opens, before the editor has the
/// terminal in raw mode, is written as it is (rustyline ends the row
/// itself only in raw mode): it must reach the printer ending its own
/// row, or the prompt's first draw writes over it.
#[test]
fn a_line_above_the_prompt_ends_its_own_row() {
    let (printed, seen) = mpsc::channel();
    let above = printing(Recording(printed));
    for (line, row) in [
        (
            "Left the questions unanswered.",
            "Left the questions unanswered.\n",
        ),
        ("two\nrows", "two\nrows\n"),
        ("ended\n", "ended\n"),
    ] {
        above.send(line.to_owned()).unwrap();
        let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, row, "{line:?}");
    }
}

/// The line prompt's mark is in the accent where color shows, and as
/// it is with `NO_COLOR`.
#[test]
fn the_prompts_mark_is_in_the_accent_unless_no_color() {
    let [color, no_color] = [true, false].map(|color| Accent {
        color,
        give_up: Arc::default(),
    });
    let painted = color.highlight_prompt(PROMPT, true);
    assert!(painted.starts_with("\x1b[36m"), "{painted:?}");
    assert!(painted.contains(PROMPT), "{painted:?}");
    assert_eq!(no_color.highlight_prompt(PROMPT, true), PROMPT);
}

/// What asks rustyline to draw again moves nothing once its row ends:
/// up a row, and the row's end back down.
#[test]
fn drawing_again_moves_the_prompt_nowhere() {
    let (printed, seen) = mpsc::channel();
    let above = printing(Recording(printed));
    GiveUp::default().ask(&above);
    let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(got, "\x1b[A\n");
}

/// The line a read would give way on is the one rustyline saw last, with
/// its cursor, whether it drew it whole or only moved the cursor; a read
/// not asked to give way raises nothing as it draws.
#[test]
fn the_line_given_way_on_is_the_last_one_seen() {
    let give_up = GiveUp::default();
    give_up.arm();
    give_up.keep("half", 4);
    give_up.drawn("half typed", 10);
    give_up.keep("half typed", 5);
    assert!(!give_up.raised.load(Ordering::SeqCst));
    assert_eq!(give_up.typed(), ("half typed".to_owned(), 5));
}
