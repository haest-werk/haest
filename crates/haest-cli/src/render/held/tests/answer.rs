//! The answer's text while the terminal's question waits: held for the
//! screen, never let go of, and not held on its way into a file.

use super::*;

/// The number in the last line of `text` (a note's count).
fn count_in_last_line(text: &str) -> Option<usize> {
    let last = text.lines().last()?;
    last.split(|c: char| !c.is_ascii_digit())
        .find(|n| !n.is_empty())?
        .parse()
        .ok()
}

/// Past the cap the oldest held LINES are let go of, counted as the lines
/// they were; the answer's text never is, so `-p ... > out.md` keeps all of
/// it.
#[test]
fn held_answer_text_is_never_let_go_of() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).inert_answer();
        let _drawn = asking(&mut r, 1, "Allow Bash?");
        r.frame(&ask_frame(1, "Allow Bash?"), Instant::now());
        r.event(
            &LoopEvent::TextDelta {
                text: "HEAD\n".into(),
            },
            Instant::now(),
        );
        r.notice(Level::Info, "oldest a\noldest b\noldest c");
        r.event(
            &LoopEvent::TextDelta {
                text: "MIDDLE\n".into(),
            },
            Instant::now(),
        );
        for n in 0..2000 {
            r.notice(Level::Info, &format!("line {n}"));
        }
        // Given up: the question's line is ended before what waited.
        r.answered(false);
    }
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_eq!(out, "HEAD\nMIDDLE\n", "the answer's start was let go of");
    assert!(!err.contains("oldest"), "the oldest line stays: {err}");
    assert!(err.contains("\nline 0\n") && err.contains("\nline 1999\n"));
    let note = err.lines().last();
    assert_eq!(count_in_last_line(&err), Some(3), "{note:?}");
}

/// Answer text into a regular file never reaches the screen, so it is not
/// held while the question waits.
#[test]
fn answer_text_into_a_file_is_not_held() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let out_then;
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        let _drawn = asking(&mut r, 1, "Allow Bash?");
        r.frame(&ask_frame(1, "Allow Bash?"), Instant::now());
        r.event(
            &LoopEvent::TextDelta {
                text: "meanwhile".into(),
            },
            Instant::now(),
        );
        out_then = r.out.len();
        r.answered(true);
    }
    assert_eq!(
        out_then,
        "meanwhile".len(),
        "held, though it goes to a file"
    );
}
