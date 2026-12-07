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

/// What asks rustyline to draw again, as its printer gets it, moves
/// nothing: rustyline writes it where its prompt's first row starts (the
/// rows it took cleared), and the cursor is back there after, the screen
/// as it was, on any row but the screen's first.
#[test]
fn drawing_again_moves_the_prompt_nowhere() {
    let (printed, seen) = mpsc::channel();
    let above = printing(Recording(printed));
    GiveUp::default().ask(&above);
    let got = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    let state = |s: &vt100::Screen| (s.contents(), s.cursor_position());
    for rows in [b"one\r\ntwo\r\n".as_slice(), &b"\r\n".repeat(23)] {
        let mut screen = vt100::Parser::default();
        screen.process(rows);
        let before = state(screen.screen());
        screen.process(got.as_bytes());
        assert_eq!(state(screen.screen()), before, "{got:?} after {before:?}");
    }
}

/// The line a read would give way on is the one rustyline saw last, with
/// its cursor, whether it drew it whole or only moved the cursor; a read
/// not asked to give way raises nothing as it draws.
#[test]
fn the_line_given_way_on_is_the_last_one_seen() {
    let give_up = GiveUp::default();
    give_up.arm(None);
    give_up.keep("half", 4);
    give_up.drawn("half typed", 10);
    give_up.keep("half typed", 5);
    assert!(!give_up.gave_way());
    assert_eq!(give_up.typed(), ("half typed".to_owned(), 5));
}

/// A line is begun when rustyline first sees it typed, and stays so as
/// it grows; emptied, the next key begins it again. A read that opens on
/// a line given way on keeps when that one was begun (T47).
#[test]
fn a_line_is_begun_when_it_is_first_seen_typed() {
    let give_up = GiveUp::default();
    give_up.arm(None);
    give_up.keep("", 0);
    assert_eq!(give_up.begun(), None, "nothing typed");
    let before = Instant::now();
    give_up.keep("y", 1);
    let begun = give_up.begun().expect("begun by its first key");
    assert!(begun >= before);
    give_up.drawn("ye", 2);
    give_up.keep("yes", 3);
    assert_eq!(give_up.begun(), Some(begun), "it grew");
    give_up.keep("", 0);
    assert_eq!(give_up.begun(), None, "emptied");

    let kept = Instant::now() - Duration::from_secs(1);
    give_up.arm(Some(kept));
    give_up.drawn("half typed", 10);
    assert_eq!(give_up.begun(), Some(kept), "opened on a kept line");
}

/// A read asked to give way that keeps reading raises nothing as it
/// draws (were it raised, SIGINT would end this test); one never asked
/// has nothing to keep.
#[test]
fn a_read_kept_reading_raises_nothing() {
    let (printed, _seen) = mpsc::channel();
    let above = printing(Recording(printed));
    let give_up = GiveUp::default();
    give_up.arm(None);
    assert!(!give_up.keep_reading(), "never asked");
    give_up.ask(&above);
    assert!(give_up.keep_reading());
    give_up.drawn("typed", 5);
    assert!(!give_up.gave_way());
}
