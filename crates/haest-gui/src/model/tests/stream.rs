//! The stream: a live answer, its tool cards and their input previews.

use super::*;

#[test]
fn deltas_stream_into_a_live_answer_that_the_assistant_frame_replaces() {
    let mut s = session();
    feed(
        &mut s,
        vec![
            user("hi"),
            model_start(),
            LoopEvent::ThinkingDelta { text: "hm".into() },
            LoopEvent::TextDelta { text: "Hel".into() },
            LoopEvent::TextDelta { text: "lo".into() },
        ],
    );
    let main = s.stream(MAIN).unwrap();
    assert!(main.streaming);
    assert_eq!(
        kinds(main),
        [
            &ItemKind::User { text: "hi".into() },
            &ItemKind::Thinking {
                text: "hm".into(),
                live: false
            },
            &ItemKind::Answer {
                text: "Hello".into(),
                live: true
            },
        ]
    );
    feed(
        &mut s,
        vec![answer(
            vec![thinking("hmm."), text("Hello!")],
            Usage::default(),
        )],
    );
    let main = s.stream(MAIN).unwrap();
    assert!(!main.streaming);
    assert_eq!(
        kinds(main)[1..],
        [
            &ItemKind::Thinking {
                text: "hmm.".into(),
                live: false
            },
            &ItemKind::Answer {
                text: "Hello!".into(),
                live: false
            },
        ]
    );
}

/// A late peer gets a call's `assistant` without its deltas (the ring
/// dropped them): the answer is whole all the same.
#[test]
fn an_answer_without_its_deltas_is_whole() {
    let mut s = session();
    feed(
        &mut s,
        vec![
            user("hi"),
            model_start(),
            answer(vec![text("Done.")], Usage::default()),
        ],
    );
    assert_eq!(
        kinds(s.stream(MAIN).unwrap())[1],
        &ItemKind::Answer {
            text: "Done.".into(),
            live: false
        }
    );
}

/// A subagent that answered after it was told to wind down reads as stopped
/// early, as its Agent card does, and a failed turn names its failure's sort.
#[test]
fn a_turn_end_says_a_wind_down_and_a_failures_sort() {
    use haest::core::{
        messages::ErrorKind,
        threshold::{Meter, Scope},
    };
    let mut wound = TurnOutcome::new(StopReason::EndTurn);
    wound.wound_down = Some(Meter::Usd(Scope::Turn));
    let mut failed = TurnOutcome::error(StopReason::Error, "no credit");
    failed.error_kind = Some(ErrorKind::PaymentRequired);
    let mut s = session();
    let ends = [wound, failed, TurnOutcome::new(StopReason::EndTurn)];
    feed(
        &mut s,
        ends.map(|e| LoopEvent::turn_end(e, Usage::default(), 0))
            .to_vec(),
    );
    let how = hows(&s);
    let meter = Meter::Usd(Scope::Turn).to_string();
    assert!(
        how[0].contains("stopped early") && how[0].contains(&meter),
        "{how:?}"
    );
    assert!(how[1].contains("payment required"), "{how:?}");
    assert!(!how[2].contains("stopped early"), "{how:?}");
}

/// A turn a cap stopped names the cap on its line, though it ends
/// `max_tokens` like a turn the model's own output limit cut, which still
/// says max tokens.
#[test]
fn a_turn_a_cap_stopped_names_the_cap_not_max_tokens() {
    let mut s = session();
    let steps = Limit::TurnSteps(3);
    feed(&mut s, vec![stopped(steps), cut_off()]);
    let how = hows(&s);
    assert_ne!(how[0], how[1]);
    assert!(how[0].contains(steps.setting()), "{how:?}");
    assert!(how[1].contains("max tokens"), "{how:?}");
}

/// A failed model call's text reads once: the call's notice says it where
/// the call failed, and the turn end it caused adds no copy. A turn end
/// whose failure no notice said (a frame that came late), and a cap's stop
/// text (a cap fails no call), still show on the turn end.
#[test]
fn a_failed_calls_text_reads_once() {
    let why = "the provider is overloaded";
    let failed_end = || {
        let end = TurnOutcome::error(StopReason::Error, why);
        LoopEvent::turn_end(end, Usage::default(), 0)
    };
    let mut call = AssistantMessage::start("p", "m");
    call.stop_reason = StopReason::Error;
    call.error_message = Some(why.into());
    let failed_call = LoopEvent::Assistant { message: call };
    let mut s = session();
    feed(
        &mut s,
        vec![user("a"), model_start(), failed_call, failed_end()],
    );
    assert_eq!(shown(&s, why), 1, "{:#?}", kinds(s.stream(MAIN).unwrap()));
    feed(&mut s, vec![user("b"), failed_end()]);
    assert_eq!(shown(&s, why), 2, "{:#?}", kinds(s.stream(MAIN).unwrap()));
    feed(&mut s, vec![user("c"), stopped(Limit::TurnSteps(3))]);
    assert_eq!(shown(&s, "Turn stopped: capped."), 1);
}

/// How many of main's rows show `text`: a notice, or a turn end's error.
fn shown(s: &SessionModel, text: &str) -> usize {
    (s.stream(MAIN).unwrap().items.iter())
        .filter(|i| match &i.kind {
            ItemKind::Notice { text: t, .. } => t.contains(text),
            ItemKind::TurnEnd(end) => end.error.as_deref().is_some_and(|e| e.contains(text)),
            _ => false,
        })
        .count()
}

/// How each turn end in main's stream says it ended (`TurnSummary::how`).
fn hows(s: &SessionModel) -> Vec<String> {
    (s.stream(MAIN).unwrap().items.iter())
        .filter_map(|i| match &i.kind {
            ItemKind::TurnEnd(end) => Some(end.how()),
            _ => None,
        })
        .collect()
}

/// The hint under each turn end in `agent`'s stream.
fn hints(s: &SessionModel, agent: &str) -> Vec<Option<&'static str>> {
    (s.stream(agent).unwrap().items.iter())
        .filter_map(|i| match &i.kind {
            ItemKind::TurnEnd(end) => Some(end.hint),
            _ => None,
        })
        .collect()
}

/// A turn a turn cap stopped tells the person how to go on, in haest-cli's
/// words (haest's own stop text does not: an agent reads it too); a turn
/// another limit stopped, or none, does not.
#[test]
fn a_turn_a_turn_cap_stopped_says_a_message_goes_on() {
    let mut s = session();
    let ends = vec![
        stopped(Limit::TurnSteps(3)),
        stopped(Limit::RequestTokens(9)),
        cut_off(),
    ];
    feed(&mut s, ends);
    let hint = "Post a message to continue; the turn caps reset each turn.";
    assert_eq!(hints(&s, MAIN), [Some(hint), None, None]);
}

/// A subagent's turn stopped by a turn cap (`max_repeats` and
/// `max_turn_tokens` stop a subagent too) gets no hint: the person's next
/// message goes to main, not to it.
#[test]
fn a_subagents_turn_a_turn_cap_stopped_gets_no_hint() {
    let mut s = session();
    let ends = [Limit::Repeats(3), Limit::TurnTokens(9)].map(stopped);
    for (seq, ev) in (1..).zip(ends) {
        s.apply(&frame(seq, 1000, Path::subagent("a1"), ev));
    }
    assert_eq!(hints(&s, "a1"), [None, None]);
}

#[test]
fn a_tool_card_gets_its_input_preview_then_its_result() {
    let mut s = session();
    let bash = call("c1", "Bash", json!({"command": "ls -la\n/tmp"}));
    feed(
        &mut s,
        vec![
            user("list"),
            model_start(),
            LoopEvent::ToolCallStart {
                id: "c1".into(),
                name: "Bash".into(),
            },
            answer(
                vec![AssistantPart::ToolCall(bash.clone())],
                Usage::default(),
            ),
        ],
    );
    let card = |s: &SessionModel| match &s.stream(MAIN).unwrap().items.last().unwrap().kind {
        ItemKind::Tool(c) => c.clone(),
        other => panic!("not a tool card: {other:?}"),
    };
    let running = card(&s);
    assert_eq!(running.preview, "ls -la /tmp");
    assert_eq!(running.status, ToolStatus::Running);
    feed(&mut s, vec![result(&bash, "total 0", true, 42)]);
    let done = card(&s);
    assert_eq!(
        done.status,
        ToolStatus::Done {
            ms: Some(42),
            error: true
        }
    );
    assert_eq!(done.result.as_deref(), Some("total 0"));
}

#[test]
fn an_item_changes_its_rev_but_keeps_its_uid_as_it_grows() {
    let mut s = session();
    feed(
        &mut s,
        vec![model_start(), LoopEvent::TextDelta { text: "a".into() }],
    );
    let before = s.stream(MAIN).unwrap().items[0].clone();
    feed(&mut s, vec![LoopEvent::TextDelta { text: "b".into() }]);
    let after = &s.stream(MAIN).unwrap().items[0];
    assert_eq!(after.uid, before.uid);
    assert!(after.rev > before.rev);
}

#[test]
fn a_frame_already_applied_is_skipped() {
    let mut s = session();
    assert!(s.apply(&frame(5, 1, main_path(), user("once"))));
    assert!(!s.apply(&frame(5, 1, main_path(), user("once"))));
    assert!(!s.apply(&frame(3, 1, main_path(), user("older"))));
    assert_eq!(s.stream(MAIN).unwrap().items.len(), 1);
}

#[test]
fn input_previews_say_what_a_call_does_on_one_line() {
    use crate::model::stream::{input_preview, one_line};
    let input = |v: serde_json::Value| v.as_object().cloned().unwrap();
    assert_eq!(
        input_preview("Read", &input(json!({"file_path": "/a/b.rs"}))),
        "/a/b.rs"
    );
    assert_eq!(input_preview("Todo", &input(json!({"n": 1}))), r#"{"n":1}"#);
    assert_eq!(input_preview("X", &input(json!({}))), "");
    assert_eq!(one_line("abcdef", 4), "abc…");
    assert_eq!(one_line("a\nb", 10), "a b");
}

/// A history drawn again shows the turn as it went by: a quiet nudge as its
/// notice only before a reply that showed (T142), never as the person's
/// words, and the reply it kept from the human not at all.
#[test]
fn a_history_draws_a_nudge_as_it_went_by_and_no_hidden_reply() {
    use haest::core::messages::Nudge;

    let mut shown = AssistantMessage::start("p", "m");
    shown.content.push(AssistantPart::text("Here it is."));
    let mut kept = AssistantMessage::start("p", "m");
    kept.content.push(AssistantPart::text("<!-- empty -->"));
    kept.hidden = true;
    // The loop's quiet nudge, as the session file holds it.
    let mut nudge = UserMessage::new("Act, or reply with nothing.");
    nudge.nudge = Some(Nudge::Quiet);
    let mut acts = AssistantMessage::start("p", "m");
    acts.content.push(AssistantPart::text("Running it."));
    let history = [
        Message::user("go"),
        Message::Assistant(shown),
        Message::User(nudge.clone()),
        Message::Assistant(kept),
        Message::user("again"),
        Message::User(nudge),
        Message::Assistant(acts),
    ];
    let s = Stream::from_history(&history, None);
    let texts: Vec<String> = (kinds(&s).into_iter())
        .filter_map(|k| match k {
            ItemKind::User { text } => Some(format!("user {text}")),
            ItemKind::Answer { text, .. } => Some(format!("answer {text}")),
            ItemKind::Guard { text } => Some(format!("notice {text}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        [
            "user go",
            "answer Here it is.",
            "user again",
            "notice Act, or reply with nothing.",
            "answer Running it.",
        ]
    );
}
