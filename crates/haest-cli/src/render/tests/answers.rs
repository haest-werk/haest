//! Where the answer goes, and how it is written: to stdout, once, one line
//! per answer.

use super::*;

#[test]
fn the_answer_goes_to_stdout_and_the_work_to_stderr() {
    let hello = LoopEvent::TextDelta {
        text: "Hello".into(),
    };
    let (out, err) = render(false, &[hello, read_result(false)]);
    assert_eq!(out, "Hello\n");
    assert!(err.contains("Read") && err.contains("src/a.rs"), "{err}");
}

#[test]
fn an_answer_whose_pieces_were_not_seen_is_written_whole_and_a_streamed_one_once() {
    // Replayed from the ring: the pieces were folded into the answer.
    let (out, _) = render(
        false,
        &[answer("from the ring"), turn_end(StopReason::EndTurn, None)],
    );
    assert_eq!(out, "from the ring\n");
    // Streamed: the pieces were the answer; it is not written again.
    let piece = LoopEvent::TextDelta {
        text: "live".into(),
    };
    let (out, _) = render(
        false,
        &[piece, answer("live"), turn_end(StopReason::EndTurn, None)],
    );
    assert_eq!(out, "live\n");
}

/// A turn a hook kept going answers twice with no tool between: each answer
/// starts its own line, never glued to the end of the one before.
#[test]
fn two_answers_in_one_turn_are_two_lines() {
    let answer = |text: &str| {
        let mut m = AssistantMessage::start("p", "m");
        m.content.push(haest::AssistantPart::text(text));
        m
    };
    let evs = [
        LoopEvent::TextDelta {
            text: "Done.".into(),
        },
        LoopEvent::Assistant {
            message: answer("Done."),
        },
        LoopEvent::TextDelta {
            text: "No tests here.".into(),
        },
        LoopEvent::Assistant {
            message: answer("No tests here."),
        },
        turn_end(StopReason::EndTurn, None),
    ];
    let (out, _) = render(false, &evs);
    assert_eq!(out, "Done.\nNo tests here.\n");
}
