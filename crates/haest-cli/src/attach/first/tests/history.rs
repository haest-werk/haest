//! The first frame with the history: from it what the ring lost, from the
//! ring what it holds, none twice, and nothing the history lacks dropped.

use haest::wire::{Answer, Answerer, ApprovalAsk, AskKind, Path, Question};

use super::*;

/// The ring holds the whole conversation: all of it from the ring, as it
/// went by, nothing from the history; the snapshot's status after the
/// frames it counts, the line that says the terminal attached last.
#[test]
fn a_ring_that_holds_it_all_draws_it_all() {
    let messages = two_turns();
    let mut came = (messages.iter().cloned().zip(1..))
        .map(|(m, n)| went_by(n, n, m))
        .collect::<Vec<_>>();
    let answer = history(4, &messages, Some(&numbered(4)));
    came.extend([reply(4, "h", Some(answer)), reply(4, "e", None)]);
    let first = first_of(&mut asked(now(State::Idle, 4)), came);
    assert!(first.earlier.is_empty());
    let all = [
        "user one",
        "answer first",
        "user two",
        "answer second",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
}

/// The ring lost the first turn: it comes from the history, the rest from
/// the ring, each message once, in order, and the gap is no news. A tool
/// result is drawn with the call it answers.
#[test]
fn what_the_ring_lost_comes_from_the_history_once() {
    let mut messages = vec![
        said("one"),
        called("c1", "ls"),
        result("c1", "Bash", "a.rs"),
    ];
    messages.extend([answered("first"), said("two"), answered("second")]);
    let ring = vec![
        gap(5),
        status(10, State::Running),
        went_by(11, 5, said("two")),
        went_by(12, 6, answered("second")),
        status(13, State::Idle),
        reply(13, "e", None),
    ];
    // The ring is in: the history is still waited for.
    let answer = history(13, &messages, Some(&numbered(6)));
    let came = [ring, vec![reply(13, "h", Some(answer))]].concat();
    let first = first_of(&mut asked(now(State::Idle, 13)), came);
    let all = [
        "user one",
        "answer ",
        "Bash a.rs",
        "answer first",
        "status running",
        "user two",
        "answer second",
        "status idle",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
    // The call's own input, from the answer that made it.
    let LoopEvent::ToolResult { call, .. } = &first.earlier[2] else {
        panic!("a tool result");
    };
    assert_eq!(call.input["command"], "ls");
}

/// A ring that holds none of the history's messages (a resumed session
/// that ran no turn yet; a haest that numbers no message, or a
/// conversation that keeps no numbers and sends each as none): the
/// history whole, then only what came after it.
#[test]
fn a_ring_that_holds_none_of_it_draws_the_history_then_what_came_after() {
    let messages = two_turns();
    for numbers in [Some(numbered(4)), Some(vec![None; 4]), None] {
        let resumed = Outbound::Notice {
            level: Level::Info,
            text: "resumed".into(),
        };
        let ring = vec![
            wire_frame(1, resumed),
            went_by(2, 9, said("unnumbered in the history")),
            status(3, State::Idle),
        ];
        let answer = history(2, &messages, numbers.as_deref());
        let came = [ring, vec![reply(3, "e", None), reply(3, "h", Some(answer))]].concat();
        let first = first_of(&mut asked(now(State::Idle, 2)), came);
        let all = [
            "user one",
            "answer first",
            "user two",
            "answer second",
            "status idle",
            "status idle",
            "notice",
        ];
        assert_eq!(drawn(&first), all, "{numbers:?}");
    }
}

/// An approval ask the ring holds from before the history's seq (a
/// subagent's, asked between turns) is still open: it is drawn, so the
/// next line typed answers it, wherever it falls, and so is the
/// subagent's work. Main's own frames from then are the history's.
#[test]
fn an_ask_from_before_the_history_is_still_drawn() {
    let mut sub = went_by(21, 1, said("the subagent's task"));
    sub.path = Path::subagent("a1");
    let ask = ApprovalAsk::new(23, "Bash", "delete the build dir", "rm -rf build");
    let done = Outbound::Notice {
        level: Level::Info,
        text: "main's turn is done".into(),
    };
    let ring = vec![
        gap(20),
        sub,
        wire_frame(22, done),
        wire_frame(23, Outbound::ApprovalAsk(ask)),
        status(24, State::Idle),
        reply(24, "e", None),
    ];
    let answer = history(24, &two_turns(), Some(&numbered(4)));
    let came = [ring, vec![reply(24, "h", Some(answer))]].concat();
    let first = first_of(&mut asked(now(State::Idle, 24)), came);
    let all = [
        "user one",
        "answer first",
        "user two",
        "answer second",
        "user the subagent's task",
        "ask 23",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
}

/// Of the asks the ring holds from before the history's seq, in a
/// conversation that numbers no message (so the ring's frames are drawn
/// after the whole history): one answered or withdrawn by then is over,
/// and neither it, its question nor its end is drawn; one still open then
/// is drawn, and so is its end when it came after.
#[test]
fn an_ask_over_before_the_history_is_not_drawn_again() {
    let ask = |n| {
        let ask = ApprovalAsk::new(n, "Bash", "delete the build dir", "rm -rf build");
        wire_frame(n, Outbound::ApprovalAsk(ask))
    };
    let question = |seq, n| {
        let q = Question::new("Allow Bash? ", AskKind::Permission).with_approval(n);
        wire_frame(seq, Outbound::Ask(q))
    };
    let answered = |seq, ask| {
        let (answer, by) = (Some(Answer::Allow), Answerer::Peer);
        wire_frame(seq, Outbound::ApprovalAnswered { ask, answer, by })
    };
    let ring = vec![
        gap(20),
        // Answered before the history: over.
        ask(21),
        question(22, 21),
        answered(23, 21),
        // Withdrawn before it: over.
        ask(24),
        wire_frame(25, Outbound::ApprovalWithdrawn { ask: 24 }),
        // Open when the history was read, answered after.
        ask(26),
        // Open still.
        ask(27),
        question(28, 27),
        status(29, State::Idle),
        answered(30, 26),
        reply(30, "e", None),
    ];
    let answer = history(29, &two_turns(), None);
    let came = [ring, vec![reply(30, "h", Some(answer))]].concat();
    let first = first_of(&mut asked(now(State::Idle, 30)), came);
    let all = [
        "user one",
        "answer first",
        "user two",
        "answer second",
        "ask 26",
        "ask 27",
        "question Some(27)",
        "answered 26",
        "status idle",
        "notice",
    ];
    assert_eq!(drawn(&first), all);
}

/// A message the session holds no number of (a compaction's summary)
/// never went by as one: left out. A message this haest cannot read is
/// left out with its number, and the rest still line up.
#[test]
fn a_summary_and_a_message_this_haest_cannot_read_are_left_out() {
    let summary = said("the summary of what came before");
    let mut reply_of = history(0, &[summary, said("kept"), answered("kept too")], None);
    reply_of["messages"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({"role": "hologram"}));
    reply_of["numbers"] = json!([null, 7, 8, 9]);
    let came = vec![reply(0, "e", None), reply(0, "h", Some(reply_of))];
    let first = first_of(&mut asked(now(State::Idle, 0)), came);
    let all = ["user kept", "answer kept too", "status idle", "notice"];
    assert_eq!(drawn(&first), all);
}

/// The history the ring lost is drawn as the turn went by: the loop's
/// re-prompt as the notice it was ([`LoopEvent::Guard`]), never as the
/// person's words; a quiet nudge and the reply it kept from the human not
/// at all; and a quiet nudge whose reply acted as its notice, then the
/// reply (T142).
#[test]
fn a_nudge_is_drawn_as_it_went_by_and_a_hidden_reply_not_at_all() {
    use haest::{UserMessage, core::messages::Nudge};

    let Message::Assistant(mut kept) = answered("<!-- empty -->") else {
        unreachable!()
    };
    kept.hidden = true;
    // The loop's nudges, as the session file holds them.
    let nudged = |text: &str, kind| {
        let mut nudge = UserMessage::new(text);
        nudge.nudge = Some(kind);
        Message::User(nudge)
    };
    let messages = vec![
        said("go"),
        answered(""),
        nudged("Say something.", Nudge::EmptyReprompt),
        answered("Here it is."),
        nudged("Act, or reply with nothing.", Nudge::Quiet),
        Message::Assistant(kept),
        said("again"),
        answered("Now I'll run it."),
        nudged("Act, or reply with nothing.", Nudge::Quiet),
        answered("Running it."),
    ];
    let drawn: Vec<String> = (super::super::transcript::events(messages).iter())
        .map(|ev| match ev {
            LoopEvent::User { message } => format!("user {}", message.content),
            LoopEvent::Assistant { message } => format!("answer {}", message.text()),
            LoopEvent::Guard { text } => format!("notice {text}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(
        drawn,
        [
            "user go",
            "answer ",
            "notice Say something.",
            "answer Here it is.",
            "user again",
            "answer Now I'll run it.",
            "notice Act, or reply with nothing.",
            "answer Running it.",
        ]
    );
}
