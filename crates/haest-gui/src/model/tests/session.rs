//! A gap and the history that rebuilds it, the header's status, a short
//! id, and the notices the stream leaves out.

use super::*;

#[test]
fn a_gap_marks_the_stream_and_history_rebuilds_it_then_frames_resume_after_its_seq() {
    let mut s = session();
    feed(&mut s, vec![user("first"), model_start()]);
    let gap = Envelope::connection(
        "s1",
        2,
        Body::Wire(Outbound::Gap {
            after: 2,
            missed: Some(9),
        }),
    );
    assert!(s.apply(&gap));
    assert_eq!(s.gap, Some(Some(9)));
    assert!(matches!(
        kinds(s.stream(MAIN).unwrap()).last(),
        Some(ItemKind::Lost {
            missed: Some(9),
            caught_up: false
        })
    ));
    assert!(s.timelines[MAIN].turns[0].partial);

    let c = call("c1", "Read", json!({"path": "/x"}));
    let mut a = AssistantMessage::start("p", "m");
    a.content = vec![text("reading"), AssistantPart::ToolCall(c.clone())];
    let messages = vec![
        Message::user("first"),
        Message::Assistant(a),
        Message::Tool(ToolResultMessage {
            tool_call_id: "c1".into(),
            tool_name: "Read".into(),
            content: "data".into(),
            is_error: false,
            media: Vec::new(),
        }),
    ];
    s.apply_history(11, &messages);
    assert_eq!(s.gap, None);
    let main = s.stream(MAIN).unwrap();
    assert!(matches!(&main.items[2].kind, ItemKind::Tool(card)
        if card.preview == "/x"
        && card.status == ToolStatus::Done { ms: None, error: false }
        && card.result.as_deref() == Some("data")));
    assert!(matches!(
        main.items.last().unwrap().kind,
        ItemKind::Lost {
            missed: Some(9),
            caught_up: true
        }
    ));
    // Frames the history already holds are skipped; later ones apply.
    let before = s.stream(MAIN).unwrap().items.len();
    assert!(!s.apply(&frame(10, 5, main_path(), user("old"))));
    assert!(!s.apply(&frame(11, 5, main_path(), user("old"))));
    assert!(s.apply(&frame(12, 5, main_path(), user("new"))));
    assert_eq!(s.stream(MAIN).unwrap().items.len(), before + 1);
}

#[test]
fn status_frames_keep_the_header_current() {
    let mut s = session();
    let mut now = Snapshot::default();
    now.state = State::Running;
    now.session = "sess".into();
    now.model_spec = "anthropic:claude-haiku-5-5".into();
    now.effort = Some("low".into());
    now.usd = Some(0.0123);
    now.usd_estimated = true;
    now.queued = 2;
    now.inputs = 1;
    now.messages = 4;
    now.last_seq = 9;
    s.apply(&frame(1, 1, main_path(), Outbound::Status(now)));
    assert_eq!(s.state, State::Running);
    assert_eq!(s.model, "anthropic:claude-haiku-5-5");
    assert_eq!(s.effort.as_deref(), Some("low"));
    assert_eq!((s.queued, s.inputs), (2, 1), "of what waits, the input");
    assert_eq!((s.messages, s.usd), (4, Some(0.0123)));
    assert!(s.usd_estimated, "the spend holds haest's estimate");
}

#[test]
fn a_short_id_is_eight_chars() {
    assert_eq!(short("0123456789abcdef"), "01234567");
    assert_eq!(short("abc"), "abc");
}

// Found in the critique: haest's "Subagents running: N" notices repeat what
// the subagent's own row and the Agents tab already say.
#[test]
fn subagent_count_notices_are_left_out_other_notices_stay() {
    let mut s = session();
    let note = |text: &str| Outbound::Notice {
        level: Level::Info,
        text: text.into(),
    };
    s.apply(&frame(1, 10, main_path(), note("Subagents running: 1")));
    s.apply(&frame(2, 20, main_path(), note("Subagents running: 0")));
    s.apply(&frame(
        3,
        30,
        main_path(),
        note("Compacted the conversation"),
    ));
    let texts: Vec<_> = kinds(s.stream(MAIN).unwrap())
        .into_iter()
        .filter_map(|k| match k {
            ItemKind::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["Compacted the conversation"]);
}
