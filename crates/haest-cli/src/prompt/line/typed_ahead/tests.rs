use super::*;

/// Each line ended with Enter is a paragraph, then the one not ended; a
/// blank line typed adds none.
#[test]
fn each_line_typed_ahead_is_a_paragraph_and_the_half_line_comes_last() {
    assert_eq!(text(b"one\n\ntwo\nhalf"), "one\n\ntwo\n\nhalf");
    assert_eq!(text(b"one\n"), "one");
    assert_eq!(text(b""), "");
}

/// A bracketed paste keeps its line ends, on the line it was pasted into;
/// an arrow's escape, an Alt key's and a control byte are no text.
#[test]
fn a_paste_keeps_its_line_ends_and_other_keys_escapes_are_left_out() {
    let typed = b"see \x1b[200~a\nb\x1b[201~ here\nx\x1b[Ay\x1bz\x01!";
    assert_eq!(text(typed), "see a\nb here\n\nxy!");
}

/// Round 2 UI N1: a lone Esc is no text, and takes nothing after it with
/// it: the line end after it still ends the line. An Alt key (Esc and a
/// key) is left out whole.
#[test]
fn a_lone_esc_takes_nothing_after_it() {
    assert_eq!(text(b"one\x1b\ntwo"), "one\n\ntwo");
    assert_eq!(text(b"one\x1b"), "one");
    assert_eq!(text(b"a\x1bbc"), "ac");
    assert_eq!(text(b"x\x1b\x1b[Ay"), "xy");
}

/// Round 3 UI N4: the keys that send `ESC O` and a final byte (F1-F4,
/// keypad keys, arrows in application cursor mode) are no text either: F1
/// (`ESC O P`) left a "P" behind, read as Alt+O and then a P typed.
#[test]
fn an_ss3_key_leaves_nothing_behind() {
    assert_eq!(text(b"a\x1bOPb"), "ab");
    assert_eq!(text(b"a\x1bOAb\x1bOSc"), "abc");
    assert_eq!(text(b"one\x1bO\ntwo"), "one\n\ntwo");
}

/// A pipe holding `bytes`, its writer gone: what [`queued_line`] takes
/// from it, call by call.
fn piped(bytes: &[u8]) -> std::io::PipeReader {
    use std::io::Write as _;
    let (read, mut write) = std::io::pipe().unwrap();
    write.write_all(bytes).unwrap();
    drop(write);
    read
}

fn take(read: &std::io::PipeReader) -> Option<Queued> {
    use std::os::fd::AsRawFd as _;
    queued_line(read.as_raw_fd())
}

/// T76: the first queued line is taken whole, byte by byte to its
/// Enter, and what follows it stays queued for the next take.
#[tokio::test]
async fn queued_line_takes_one_line_and_leaves_the_rest() {
    let read = piped(b"one\ntwo\nhalf");
    assert_eq!(take(&read), Some(Queued::Line("one".into())));
    assert_eq!(take(&read), Some(Queued::Line("two".into())));
    assert_eq!(take(&read), Some(Queued::Partial("half".into())));
    assert_eq!(take(&read), None);
}

/// T76 review round 2: a lone Esc and an `ESC O` take nothing after
/// them past their own final byte, as in `text`: the Enter after
/// either still ends the line, and the next line stays queued.
#[tokio::test]
async fn queued_line_lone_esc_and_ss3_leave_the_enter() {
    let read = piped(b"one\x1b\ntwo\n");
    assert_eq!(take(&read), Some(Queued::Line("one".into())));
    assert_eq!(take(&read), Some(Queued::Line("two".into())));
    let read = piped(b"one\x1bO\ntwo\n");
    assert_eq!(take(&read), Some(Queued::Line("one".into())));
    assert_eq!(take(&read), Some(Queued::Line("two".into())));
    let read = piped(b"a\x1bOPb\n");
    assert_eq!(take(&read), Some(Queued::Line("ab".into())));
    // The second Esc is a key of its own: the CSI after it is still one
    // key, and the line after it still ends the line.
    let read = piped(b"x\x1b\x1b[Ay\n");
    assert_eq!(take(&read), Some(Queued::Line("xy".into())));
    let read = piped(b"a\x1bbc\n");
    assert_eq!(take(&read), Some(Queued::Line("ac".into())));
    let read = piped(b"one\x1b");
    assert_eq!(take(&read), Some(Queued::Partial("one".into())));
    // Alt + a non-ASCII char drops the char whole, as `text` does.
    let read = piped("a\x1bés\n".as_bytes());
    assert_eq!(take(&read), Some(Queued::Line("as".into())));
    // An Alt char cut off by the queue's end leaves the line so far.
    let read = piped(b"a\x1b\xc3");
    assert_eq!(take(&read), Some(Queued::Partial("a".into())));
    // A C1 control (U+0085, as only a paste sends) is text on both
    // paths: kept by `text` and by the byte loop alike.
    assert_eq!(text(b"one\xc2\x85\n"), "one\u{85}");
    let read = piped(b"one\xc2\x85\n");
    assert_eq!(take(&read), Some(Queued::Line("one\u{85}".into())));
}

/// A paste's line ends stay in its line, as in `text`; nothing queued
/// takes nothing.
#[tokio::test]
async fn queued_line_keeps_a_pastes_line_ends() {
    let read = piped(b"a\x1b[200~x\ny\x1b[201~b\n");
    assert_eq!(take(&read), Some(Queued::Line("ax\nyb".into())));
    assert_eq!(take(&piped(b"")), None);
}
