//! The open prompt (`above.rs`): while it is open a notice and the answer
//! go above it through the line editor's printer, a whole line at a time;
//! once it closes, or the printer is gone, to stderr again.

use super::*;

#[test]
fn while_the_prompt_is_open_a_notice_goes_above_it_and_after_it_back_to_stderr() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.prompt_opens(Some(tx.into()));
        assert!(r.prompting());
        r.notice(Level::Info, "job b1 exited");
        r.prompt_closes(None);
        assert!(!r.prompting());
        r.notice(Level::Info, "after");
    }
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["job b1 exited"]);
    assert_eq!(String::from_utf8(err).unwrap(), "after\n");
    assert!(out.is_empty());
}

/// `haest attach` keeps the prompt open while a turn runs: the answer goes
/// above it a whole line at a time, never onto the line being typed, and
/// what is left of it once it ends.
#[test]
fn while_the_prompt_is_open_the_answer_goes_above_it_line_by_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.prompt_opens(Some(tx.into()));
        for text in ["first ", "line\nsecond", " line"] {
            r.event(&LoopEvent::TextDelta { text: text.into() }, Instant::now());
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["first line"]);
        r.event(&answer("first line\nsecond line"), Instant::now());
    }
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), ["second line"]);
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    assert!(err.is_empty());
}

#[test]
fn a_notice_falls_back_to_stderr_when_the_printer_is_gone() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    drop(rx);
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    r.prompt_opens(Some(tx.into()));
    r.notice(Level::Info, "still heard");
    drop(r);
    assert_eq!(String::from_utf8(err).unwrap(), "still heard\n");
}
