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

/// While an ask is open, y / a / n answer the oldest one; with none
/// open, or any other line, it is input.
#[test]
fn a_yes_answers_the_oldest_ask_open_and_is_input_when_none_is() {
    let mut view = View::default();
    assert_eq!(view.line("y"), Line::Send("y".into()));
    let Shown::Line(Level::Warning, question) = view.frame(&approval_ask(3)) else {
        panic!("an ask is a question");
    };
    assert!(question.contains("rm -rf build") && question.contains("y (yes)"));
    view.frame(&approval_ask(4));
    assert_eq!(view.line("fix it"), Line::Send("fix it".into()));
    let allow = Answer::Allow;
    assert_eq!(
        view.line(" Y "),
        Line::Answer {
            ask: 3,
            answer: allow
        }
    );
    // Its answer in the stream: typed here, so no line.
    assert_eq!(view.frame(&answered(5, 3, allow)), Shown::Nothing);
    let always = Answer::Always;
    assert_eq!(
        view.line("always"),
        Line::Answer {
            ask: 4,
            answer: always
        }
    );
}

/// An ask answered elsewhere, or withdrawn, says so and is no longer
/// open.
#[test]
fn an_ask_answered_elsewhere_or_withdrawn_says_so_and_closes() {
    let mut view = View::default();
    view.frame(&approval_ask(3));
    let Shown::Line(_, said) = view.frame(&answered(4, 3, Answer::Deny)) else {
        panic!("an answer from elsewhere is a line");
    };
    assert!(said.contains("Denied"), "{said}");
    assert_eq!(view.line("n"), Line::Send("n".into()));

    view.frame(&approval_ask(5));
    let withdrawn = wire_frame(6, Outbound::ApprovalWithdrawn { ask: 5 });
    assert!(matches!(view.frame(&withdrawn), Shown::Line(..)));
    assert_eq!(view.line("y"), Line::Send("y".into()));
    // One that was never open here is no news.
    assert_eq!(view.frame(&withdrawn), Shown::Nothing);
}

/// The answer to an ask this terminal never saw (it fell in the ring's
/// gap), or saw end already, is no news, as its withdrawal is.
#[test]
fn an_answer_to_an_ask_not_open_here_is_no_news() {
    let mut view = View::default();
    assert_eq!(view.frame(&answered(4, 3, Answer::Allow)), Shown::Nothing);
    view.frame(&approval_ask(5));
    assert!(matches!(
        view.frame(&answered(6, 5, Answer::Deny)),
        Shown::Line(..)
    ));
    assert_eq!(view.frame(&answered(7, 5, Answer::Deny)), Shown::Nothing);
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
        let shown = view.frame(&wire_frame(4, body));
        assert_eq!(view.line("n"), Line::Send("n".into()), "{answer}: closed");
        shown
    };
    let unknown = said("allow_session");
    assert!(matches!(unknown, Shown::Line(..)), "{unknown:?}");
    assert_ne!(unknown, said("deny"));
}

#[test]
fn the_prompts_own_words_leave_stop_or_help() {
    let mut view = View::default();
    for leave in ["/detach", "/exit", " /quit "] {
        assert_eq!(view.line(leave), Line::Detach);
    }
    assert_eq!(view.line("/stop"), Line::Stop);
    assert_eq!(view.line("/help"), Line::Help);
    assert_eq!(view.line("/expand"), Line::Expand);
    assert_eq!(view.line("/compact"), Line::Send("/compact".into()));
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
    assert!(matches!(view.frame(&answer(1, ASKS)), Shown::FrameThen(..)));
    let shows = "```anvil\n@note\n? Done\n```\n";
    assert_eq!(view.frame(&answer(2, shows)), Shown::Frame);
    // Only the kinds the session asks: a choice to a session that asks
    // inputs only, or none, asks nothing.
    for kinds in [&["input"][..], &[]] {
        let mut view = knowing(kinds);
        assert_eq!(view.frame(&answer(1, ASKS)), Shown::Frame, "{kinds:?}");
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
    let mut view = View::new("inv".into(), Host::Background);
    assert_eq!(view.frame(&answer(1, ASKS)), Shown::Frame);
    let refused = Shown::Line(Level::Error, "no such session".into());
    assert_eq!(view.frame(&reply(2, "other", false, None)), refused);
    let not_asked = Shown::Line(Level::Info, NOT_ASKED_HERE.into());
    assert_eq!(view.frame(&inventory(&["choice", "someday"])), not_asked);
    assert!(matches!(view.frame(&answer(4, ASKS)), Shown::FrameThen(..)));

    let mut view = View::new("inv".into(), Host::Background);
    view.frame(&answer(1, ASKS));
    assert_eq!(view.frame(&inventory(&["someday"])), Shown::Nothing);
    assert_eq!(view.frame(&answer(4, ASKS)), Shown::Frame);
}

/// Ctrl+C here asks an interrupt only where it stops what runs: a turn, in
/// any session; the human's /compact in a background session, whose slash
/// commands an interrupt stops; never while idle, and never a /compact a
/// terminal's session runs (only that terminal stops it).
#[test]
fn ctrl_c_stops_a_turn_and_a_background_sessions_compaction() {
    let status = |seq, state| wire_frame(seq, Outbound::Status(status_of(state, "m")));
    for host in [Host::Background, Host::Terminal] {
        let mut view = View::new("inv".into(), host);
        assert_eq!(view.stops(), None, "idle");
        assert_eq!(view.frame(&status(1, State::Running)), Shown::Frame);
        assert!(view.stops().is_some(), "a turn, {host:?}");
        view.frame(&status(2, State::Idle));
        assert_eq!(view.stops(), None, "idle again");
        view.frame(&status(3, State::Compacting));
        let stops = view.stops().is_some();
        assert_eq!(stops, host == Host::Background, "a compaction, {host:?}");
    }
}
