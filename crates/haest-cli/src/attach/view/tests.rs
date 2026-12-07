//! What an attached terminal shows of each frame, and what a typed line
//! means there.

use haest::{
    settings::AnvilKinds,
    wire::{Answerer, ApprovalAsk, Reply},
};
use serde_json::json;

use super::*;
use crate::render::tests::{loop_frame, status_of, wire_frame};

fn approval_ask(ask: u64) -> Frame {
    let frame = ApprovalAsk::new(ask, "Bash", "delete the build dir", "rm -rf build");
    wire_frame(ask, Outbound::ApprovalAsk(frame))
}

fn answered(seq: u64, ask: u64, answer: Answer) -> Frame {
    let by = Answerer::Peer;
    let answer = Some(answer);
    wire_frame(seq, Outbound::ApprovalAnswered { ask, answer, by })
}

/// Every line the prompt takes is input, a `y` too, an ask open or not: an
/// approval is asked as a question of its own (the follower draws it), so
/// its frame shows nothing here, and its answer typed here is no news.
#[test]
fn a_yes_at_the_prompt_is_input_and_an_ask_is_its_own_question() {
    let mut view = View::default();
    assert_eq!(View::line("y"), Line::Send("y".into()));
    assert_eq!(view.frame(&approval_ask(3)), Shown::Nothing);
    for typed in [" Y ", "always", "n"] {
        assert_eq!(View::line(typed), Line::Send(typed.into()));
    }
    view.answered_here(3);
    assert_eq!(view.frame(&answered(5, 3, Answer::Allow)), Shown::Nothing);
}

/// An ask answered elsewhere, or withdrawn, says so and is no longer
/// open.
#[test]
fn an_ask_answered_elsewhere_or_withdrawn_says_so_and_closes() {
    let mut view = View::default();
    view.frame(&approval_ask(3));
    let deny = answered(4, 3, Answer::Deny);
    let Shown::Line(_, said) = view.frame(&deny) else {
        panic!("an answer from elsewhere is a line");
    };
    assert!(said.contains("Denied"), "{said}");
    assert_eq!(view.frame(&deny), Shown::Nothing, "closed");

    view.frame(&approval_ask(5));
    let withdrawn = wire_frame(6, Outbound::ApprovalWithdrawn { ask: 5 });
    assert!(matches!(view.frame(&withdrawn), Shown::Line(..)));
    // No longer open here: no news.
    assert_eq!(view.frame(&withdrawn), Shown::Nothing);
}

/// The answer to an ask this terminal never saw (it fell in the ring's
/// gap), or saw end already, is no news, as its withdrawal is.
#[test]
fn an_answer_to_an_ask_not_open_here_is_no_news() {
    let mut view = View::default();
    let deny = |seq| answered(seq, 5, Answer::Deny);
    let never_seen = answered(4, 3, Answer::Allow);
    assert_eq!(view.frame(&never_seen), Shown::Nothing);
    view.frame(&approval_ask(5));
    assert!(matches!(view.frame(&deny(6)), Shown::Line(..)));
    assert_eq!(view.frame(&deny(7)), Shown::Nothing);
}

/// An answer a newer haest adds (`allow_session`) is no word this haest
/// knows: the ask closes, and the line never says it was denied, as the
/// call may well run.
#[test]
fn an_answer_this_haest_does_not_know_is_never_said_as_a_denial() {
    let said = |answer: &str| {
        let mut view = View::default();
        view.frame(&approval_ask(3));
        let line = json!({"type": "approval_answered", "ask": 3, "answer": answer, "by": "peer"});
        let body: Outbound = serde_json::from_value(line).unwrap();
        let frame = wire_frame(4, body);
        let shown = view.frame(&frame);
        assert_eq!(view.frame(&frame), Shown::Nothing, "{answer}: closed");
        shown
    };
    let unknown = said("allow_session");
    assert!(matches!(unknown, Shown::Line(..)), "{unknown:?}");
    assert_ne!(unknown, said("deny"));
}

#[test]
fn the_prompts_own_words_leave_stop_or_help() {
    for leave in ["/detach", "/exit", " /quit "] {
        assert_eq!(View::line(leave), Line::Detach);
    }
    assert_eq!(View::line("/stop"), Line::Stop);
    assert_eq!(View::line("/help"), Line::Help);
    assert_eq!(View::line("/expand"), Line::Expand);
    assert_eq!(View::line("/compact"), Line::Send("/compact".into()));
}

const ASKS: &str = "```anvil\n@choice id=env\n? Where?\n- a | A\n- b | B\n```\n";

/// Main's answer `text`, as frame `seq`.
fn answer(seq: u64, text: &str) -> Frame {
    let mut message = haest::AssistantMessage::start("p", "m");
    message
        .content
        .push(haest::AssistantPart::Text { text: text.into() });
    loop_frame(seq, LoopEvent::Assistant { message })
}

/// The view of a session whose inventory said it asks `kinds`.
fn knowing(kinds: &[&str]) -> View {
    let kinds = AnvilKinds::from_words(kinds.iter().copied()).unwrap();
    View {
        anvil: Kinds::Known(kinds),
        ..View::default()
    }
}

/// An answer that asks ANVIL questions of a kind the session asks is
/// shown, and says they are not asked here; one that asks none is
/// shown alone.
#[test]
fn an_answer_with_questions_says_they_are_not_asked_here() {
    let mut view = knowing(&["choice"]);
    let asked = view.frame(&answer(1, ASKS));
    assert!(matches!(asked, Shown::FrameThen(..)), "{asked:?}");
    let shows = "```anvil\n@note\n? Done\n```\n";
    assert_eq!(view.frame(&answer(2, shows)), Shown::Frame);
    // Only the kinds the session asks: a choice to a session that asks
    // inputs only, or none, asks nothing.
    for kinds in [&["input"][..], &[]] {
        let mut view = knowing(kinds);
        let shown = view.frame(&answer(1, ASKS));
        assert_eq!(shown, Shown::Frame, "{kinds:?}");
    }
}

/// The kinds come with the inventory's reply, which waits for a running
/// turn to end: main's last answer before it is judged once it comes,
/// and a kind this haest does not know asks nothing. Another request's
/// refusal is still said.
#[test]
fn an_answer_before_the_inventory_is_judged_when_it_comes() {
    let reply = |seq, id: &str, ok: bool, result| {
        let reply = match (ok, result) {
            (true, Some(result)) => Reply::done(id).with_result(result),
            (true, None) => Reply::done(id),
            (false, _) => Reply::refused(id, "no such session").into(),
        };
        wire_frame(seq, Outbound::Reply(reply))
    };
    let inventory = |kinds: &[&str]| {
        let offered = json!({"version": "x", "tools": [], "commands": [], "skills": [],
            "agents": [], "mcpServers": [], "anvil": kinds});
        reply(3, "inv", true, Some(offered))
    };
    let mut view = View::new("inv".into());
    assert_eq!(view.frame(&answer(1, ASKS)), Shown::Frame);
    let refused = Shown::Line(Level::Error, "no such session".into());
    assert_eq!(view.frame(&reply(2, "other", false, None)), refused);
    let not_asked = Shown::Line(Level::Info, NOT_ASKED_HERE.into());
    let known = view.frame(&inventory(&["choice", "someday"]));
    assert_eq!(known, not_asked);
    let asked = view.frame(&answer(4, ASKS));
    assert!(matches!(asked, Shown::FrameThen(..)), "{asked:?}");

    let mut view = View::new("inv".into());
    view.frame(&answer(1, ASKS));
    assert_eq!(view.frame(&inventory(&["someday"])), Shown::Nothing);
    assert_eq!(view.frame(&answer(4, ASKS)), Shown::Frame);
}

/// Ctrl+C here stops a turn alone, as haest-gui's Interrupt does: never
/// while idle, and never the human's /compact (whether an interrupt stops
/// one depends on the session's host, which the wire does not say: PLAN
/// G17). A second Ctrl+C in the turn it stopped detaches, as one process
/// quits there (review N3); the next turn's first stops it again.
#[test]
fn ctrl_c_stops_a_turn_alone_and_a_second_detaches() {
    let status = |seq, state| wire_frame(seq, Outbound::Status(status_of(state, "m")));
    let mut view = View::default();
    assert_eq!(view.ctrl_c(), CtrlC::Nothing, "idle");
    assert_eq!(view.frame(&status(1, State::Running)), Shown::Frame);
    assert_eq!(view.ctrl_c(), CtrlC::Stop, "a turn");
    view.frame(&status(2, State::Running));
    assert_eq!(view.ctrl_c(), CtrlC::Detach, "the same turn, stopped");
    view.frame(&status(3, State::Idle));
    assert_eq!(view.ctrl_c(), CtrlC::Nothing, "idle again");
    view.frame(&status(4, State::Running));
    assert_eq!(view.ctrl_c(), CtrlC::Stop, "the next turn");
    view.frame(&status(5, State::Compacting));
    assert_eq!(view.ctrl_c(), CtrlC::Nothing, "a compaction");
}
