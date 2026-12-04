mod tone;

use std::time::Instant;

use haest::{LoopEvent, StopReason, wire::Outbound};
use tokio::sync::oneshot::{self, error::TryRecvError};

use crate::render::{
    Asked, Kind, Level, Renderer, Tone,
    tests::{read_result, turn_end, wire_frame},
};

/// Frame `seq` of the stream: the question `text`.
pub(crate) fn ask_frame(seq: u64, text: &str) -> haest::session::Frame {
    let (text, approval) = (text.into(), None);
    wire_frame(seq, Outbound::Ask { text, approval })
}

/// Frame `seq` of the stream: a line for the human.
fn notice_frame(seq: u64, text: &str) -> haest::session::Frame {
    let (level, text) = (Level::Info, text.into());
    wire_frame(seq, Outbound::Notice { level, text })
}

/// `r` asks the terminal's own question `text` as frame `seq`: what tells
/// its prompter it was drawn.
pub(crate) fn asking<O: std::io::Write, E: std::io::Write>(
    r: &mut Renderer<O, E>,
    seq: u64,
    text: &str,
) -> oneshot::Receiver<()> {
    let (tell, drawn) = oneshot::channel();
    let asked = Asked {
        kind: Kind::Permission,
        tool: Some("Bash".into()),
    };
    r.answering(ask_frame(seq, text), tell, asked, false, Tone::Warning);
    drawn
}

/// While the terminal's own question waits, nothing else reaches the screen:
/// not a subagent's many-line description that draws a question of its own,
/// a tool line or the main agent's answer (stdout may be the screen too).
/// Once it is answered they follow, in order.
#[test]
fn nothing_lands_below_the_question_until_it_is_answered() {
    let question = "  touch PWNED\n  rm -rf ./build\nAllow Bash? deletes (2 lines above)\n[y]es / [a]lways / [N]o: ";
    let forged = format!(
        "{}  rm -rf ./build\nAllow Bash? deletes\n[y]es / [a]lways / [N]o: ",
        "\n".repeat(30)
    );
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (out_then, err_then);
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).inert_answer();
        let mut drawn = asking(&mut r, 1, question);
        r.frame(&ask_frame(1, question), Instant::now());
        assert_eq!(drawn.try_recv(), Ok(()), "its prompter is told");
        r.notice(Level::Info, &forged);
        r.event(&read_result(false), Instant::now());
        r.event(
            &LoopEvent::TextDelta {
                text: "meanwhile".into(),
            },
            Instant::now(),
        );
        r.event(&turn_end(StopReason::EndTurn, None), Instant::now());
        (out_then, err_then) = (r.out.len(), r.err.len());
        r.answered(true);
    }
    assert_eq!(out_then, 0, "nothing on stdout while it waits");
    assert_eq!(err_then, question.len(), "the question is the last thing");
    let (out, err) = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_eq!(out, "meanwhile\n");
    let after = &err[question.len()..];
    assert!(after.starts_with(&forged), "{after:?}");
    let tool = &after[forged.len()..];
    assert!(
        tool.contains("Read") && tool.contains("src/a.rs"),
        "{after:?}"
    );
}

/// A question given up (the read dropped, or stdin closed) ends its line
/// before what waited is shown. One given up before it was drawn holds
/// nothing, and is drawn on a line of its own when its frame comes: nothing
/// reads its answer.
#[test]
fn a_question_given_up_lets_the_lines_go() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        let _drawn = asking(&mut r, 1, "Allow Bash? x\n[y]es / [a]lways / [N]o: ");
        r.frame(
            &ask_frame(1, "Allow Bash? x\n[y]es / [a]lways / [N]o: "),
            Instant::now(),
        );
        r.notice(Level::Info, "later");
        r.answered(false);
        let _drawn = asking(&mut r, 2, "Allow Bash? y\n[y]es / [a]lways / [N]o: ");
        r.answered(false);
        r.frame(
            &ask_frame(2, "Allow Bash? y\n[y]es / [a]lways / [N]o: "),
            Instant::now(),
        );
        r.notice(Level::Info, "at once");
    }
    let err = String::from_utf8(err).unwrap();
    assert_eq!(
        err,
        "Allow Bash? x\n[y]es / [a]lways / [N]o: \nlater\nAllow Bash? y\n[y]es / [a]lways / [N]o: \nat once\n"
    );
}

/// The prompter is told only when its own question is on the screen: not
/// when an earlier question's frame is drawn late (an ask given up before
/// its frame was drawn), which takes a line of its own.
#[test]
fn the_prompter_is_told_when_its_own_question_is_drawn() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        let mut drawn = asking(&mut r, 5, "Allow Bash? new\n[y]es / [a]lways / [N]o: ");
        r.frame(
            &ask_frame(4, "Allow Bash? old\n[y]es / [a]lways / [N]o: "),
            Instant::now(),
        );
        assert_eq!(drawn.try_recv(), Err(TryRecvError::Empty), "not yet");
        r.frame(
            &ask_frame(5, "Allow Bash? new\n[y]es / [a]lways / [N]o: "),
            Instant::now(),
        );
        assert_eq!(drawn.try_recv(), Ok(()));
    }
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.ends_with("[N]o: \nAllow Bash? new\n[y]es / [a]lways / [N]o: "),
        "{err:?}"
    );

    // In json mode, once its line is written.
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, true, false);
    let mut drawn = asking(&mut r, 2, "Allow Bash?");
    r.frame(&notice_frame(1, "before"), Instant::now());
    assert_eq!(drawn.try_recv(), Err(TryRecvError::Empty), "not yet");
    r.frame(&ask_frame(2, "Allow Bash?"), Instant::now());
    assert_eq!(drawn.try_recv(), Ok(()));
}

/// A question after a block starts after a blank row, as everything that
/// follows a block does (PLAN D84's spacing); after a line it follows at
/// once.
#[test]
fn a_question_after_a_block_starts_after_a_blank_row() {
    let question = "Allow Bash?\n[y]es / [a]lways / [N]o: ";
    let drawn_after = |block: bool| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        {
            let mut r = Renderer::new(&mut out, &mut err, false, false);
            if block {
                r.event(&read_result(false), Instant::now());
            } else {
                r.notice(Level::Info, "a line");
            }
            let _drawn = asking(&mut r, 1, question);
            r.frame(&ask_frame(1, question), Instant::now());
        }
        String::from_utf8(err).unwrap()
    };
    let after_block = drawn_after(true);
    assert!(
        after_block.ends_with(&format!("\n\n{question}")),
        "{after_block:?}"
    );
    let after_line = drawn_after(false);
    assert!(
        after_line.ends_with(&format!("a line\n{question}")),
        "{after_line:?}"
    );
}

/// A question whose frame the terminal lost (it fell behind the stream) is
/// drawn before what came after it, and its prompter is told.
#[test]
fn a_question_whose_frame_was_lost_is_drawn_before_what_follows() {
    let question = "Allow Bash? x\n[y]es / [a]lways / [N]o: ";
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        let mut drawn = asking(&mut r, 5, question);
        let lost = Outbound::Gap {
            after: 3,
            missed: Some(4),
        };
        r.frame(&wire_frame(3, lost), Instant::now());
        assert_eq!(drawn.try_recv(), Err(TryRecvError::Empty), "not yet");
        r.frame(&notice_frame(7, "after it"), Instant::now());
        assert_eq!(drawn.try_recv(), Ok(()));
        r.answered(true);
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.ends_with(&format!("{question}after it\n")), "{err:?}");
}

/// In json mode a question whose frame the terminal lost is written as the
/// stream's frame: its sid and seq, so a reader that checks the one or
/// resumes by the other reads it right.
#[test]
fn in_json_a_question_whose_frame_was_lost_is_the_streams_frame() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, true, false);
        let mut drawn = asking(&mut r, 5, "Allow Bash?");
        let lost = Outbound::Gap {
            after: 3,
            missed: Some(4),
        };
        r.frame(&wire_frame(3, lost), Instant::now());
        r.frame(&notice_frame(7, "after it"), Instant::now());
        assert_eq!(drawn.try_recv(), Ok(()));
    }
    let out = String::from_utf8(out).unwrap();
    let lines: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let types: Vec<&str> = lines.iter().map(|l| l["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["gap", "ask", "notice"], "{out}");
    let ask = &lines[1];
    assert_eq!(
        (ask["sid"].as_str(), ask["seq"].as_u64()),
        (Some("s"), Some(5)),
        "{out}"
    );
    assert_eq!(ask["text"], "Allow Bash?");
}

/// A question asked once the stream has ended is never drawn, nor is one
/// that waited for its frame: their prompters hear so.
#[test]
fn a_question_the_ended_stream_never_draws_tells_its_prompter() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    let mut waited = asking(&mut r, 1, "Allow Bash?");
    r.ended();
    assert_eq!(waited.try_recv(), Err(TryRecvError::Closed));
    let mut late = asking(&mut r, 2, "Allow Bash?");
    assert_eq!(late.try_recv(), Err(TryRecvError::Closed));
}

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

/// A watcher shows another terminal's question on a line of its own: nothing
/// there answers it, so the next line does not join it.
#[test]
fn a_watcher_ends_the_questions_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        r.frame(
            &ask_frame(1, "Allow Bash? x\n[y]es / [a]lways / [N]o: "),
            Instant::now(),
        );
        r.event(&read_result(false), Instant::now());
    }
    let err = String::from_utf8(err).unwrap();
    // The question's line ends, then the block's own blank row.
    let (_, after) = err.split_once("[N]o: ").unwrap();
    assert!(
        after.starts_with("\n\n") && after.contains("src/a.rs"),
        "{err:?}"
    );
}
