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
    let above = printing(Recording(printed), Arc::default());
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
    let above = printing(Recording(printed), Arc::default());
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
    give_up.arm();
    give_up.keep("half", 4);
    give_up.drawn("half typed", 10);
    give_up.keep("half typed", 5);
    assert!(!give_up.gave_way());
    assert_eq!(give_up.typed(), ("half typed".to_owned(), 5));
}

/// A printer that prints nothing until the test lets it (`go`, once a
/// line), then hands on each line with whether the read gives way at
/// rustyline's next draw by then.
struct Gated {
    go: mpsc::Receiver<()>,
    seen: mpsc::Sender<(String, bool)>,
    give_up: Arc<GiveUp>,
}

impl ExternalPrinter for Gated {
    fn print(&mut self, msg: String) -> rustyline::Result<()> {
        let _ = self.go.recv();
        let _ = self.seen.send((msg, self.give_up.asked()));
        Ok(())
    }
}

/// Lines already on their way above the prompt when its read is asked to
/// give way are all handed to rustyline, and what makes it draw after
/// them too, before the read gives way, at the draw one more print makes:
/// rustyline takes one print at a time, so none of them is left to be
/// written after it gave way, under or into what comes next (review M2).
#[test]
fn a_read_gives_way_only_after_the_lines_sent_before_the_ask() {
    let give_up = Arc::new(GiveUp::default());
    give_up.arm();
    let (go_on, go) = mpsc::channel();
    let (shown, seen) = mpsc::channel();
    let gated = Gated {
        go,
        seen: shown,
        give_up: give_up.clone(),
    };
    let above = printing(gated, give_up.clone());
    above.send("one".to_owned()).unwrap();
    above.send("two".to_owned()).unwrap();
    give_up.ask(&above);
    let mut got = Vec::new();
    for _ in 0..4 {
        go_on.send(()).unwrap();
        got.push(seen.recv_timeout(Duration::from_secs(5)).unwrap());
    }
    let marker = format!("{DRAW_AGAIN}\n");
    let want = [
        ("one\n".to_owned(), false),
        ("two\n".to_owned(), false),
        (marker.clone(), false),
        (marker, true),
    ];
    assert_eq!(got, want);
}

/// A read asked to give way keeps reading only while it is in a history
/// search (Ctrl+R), which holds it until the search ends; a give-way that
/// is only slow to come (a loaded machine) is waited for. While it
/// searches, a draw raises nothing (were it raised, SIGINT would end this
/// test): the search ends first (review M3).
#[test]
fn only_a_history_search_keeps_a_read_asked_to_give_way() {
    let (printed, _seen) = mpsc::channel();
    let give_up = Arc::new(GiveUp::default());
    let above = printing(Recording(printed), give_up.clone());
    let accent = Accent {
        color: false,
        give_up: give_up.clone(),
    };
    give_up.arm();
    give_up.ask(&above);
    accent.highlight_prompt(PROMPT, true);
    assert!(
        !give_up.keep_reading(),
        "no search: the give-way is waited for"
    );
    accent.highlight_prompt("(reverse-i-search)`y': ", false);
    accent.highlight("y", 1);
    assert!(give_up.keep_reading(), "a search keeps it");
}

/// A read asked to give way that keeps reading raises nothing as it
/// draws, after its search ended too (were it raised, SIGINT would end
/// this test); one never asked has nothing to keep.
#[test]
fn a_read_kept_reading_raises_nothing() {
    let (printed, _seen) = mpsc::channel();
    let give_up = Arc::new(GiveUp::default());
    let above = printing(Recording(printed), give_up.clone());
    give_up.arm();
    give_up.searching(true);
    assert!(!give_up.keep_reading(), "never asked");
    give_up.ask(&above);
    assert!(give_up.keep_reading());
    give_up.searching(false);
    give_up.drawn("typed", 5);
    assert!(!give_up.gave_way());
}

/// Text given back unread opens the next read: on its own, or in front of
/// what a read that gave way kept, a blank line between, the cursor where
/// that left it.
#[tokio::test]
async fn text_given_back_opens_the_next_read_in_front_of_what_was_kept() {
    let prompt = LinePrompt::new(None, false, None).unwrap();
    prompt.give_back(1, "typed before");
    let kept = prompt.kept.lock().unwrap().clone();
    assert_eq!(kept, Some(("typed before".into(), 12)));

    *prompt.kept.lock().unwrap() = Some(("later".into(), 2));
    prompt.give_back(1, "typed before");
    let kept = prompt.kept.lock().unwrap().clone();
    assert_eq!(kept, Some(("typed before\n\nlater".into(), 16)));
}

/// T57 B8: texts given back in replies of their own go in in the order they
/// were sent, whichever came back first, ahead of what was kept, the cursor
/// where that left it.
#[tokio::test]
async fn texts_given_back_one_by_one_keep_the_order_sent() {
    for back in [[(1, "A"), (2, "B")], [(2, "B"), (1, "A")]] {
        let prompt = LinePrompt::new(None, false, None).unwrap();
        *prompt.kept.lock().unwrap() = Some(("draft".into(), 2));
        for (sent, text) in back {
            prompt.give_back(sent, text);
        }
        let kept = prompt.kept.lock().unwrap().clone();
        let front = "A\n\nB\n\n";
        assert_eq!(
            kept,
            Some((format!("{front}draft"), front.len() + 2)),
            "{back:?}"
        );
    }
}

/// Lines typed ahead come after what a read that gave way kept (typed
/// later), the cursor at their end; and a line the conversation then gives
/// back unread goes in front of both, as it was sent first.
#[tokio::test]
async fn lines_typed_ahead_open_the_next_read_after_what_was_kept() {
    let prompt = LinePrompt::new(None, false, None).unwrap();
    typed_ahead_into(&prompt.kept, "ahead");
    let kept = prompt.kept.lock().unwrap().clone();
    assert_eq!(kept, Some(("ahead".into(), 5)));

    *prompt.kept.lock().unwrap() = Some(("kept".into(), 1));
    typed_ahead_into(&prompt.kept, "ahead");
    prompt.give_back(1, "sent");
    let kept = prompt.kept.lock().unwrap().clone();
    assert_eq!(kept, Some(("sent\n\nkept\n\nahead".into(), 17)));
}
