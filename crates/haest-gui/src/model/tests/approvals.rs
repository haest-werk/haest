//! Approval asks: the queue, who answered, the call an ask holds up, and
//! what of an ask's text shows as its escape.

use super::*;

fn ask(n: u64, tool: &str) -> Outbound {
    let ask = ApprovalAsk::new(n, tool, format!("run {tool}"), "rm -rf build");
    Outbound::ApprovalAsk(
        ask.with_tool_call_id(format!("c{n}"))
            .with_key("rm -rf build"),
    )
}

fn answered(n: u64, answer: Answer, by: Answerer) -> Outbound {
    Outbound::ApprovalAnswered {
        ask: n,
        answer: Some(answer),
        by,
    }
}

/// A question a haest asks on its own terminal, on no approval ask.
fn terminal_ask(text: &str, kind: AskKind) -> Outbound {
    Outbound::Ask(Question::new(text, kind))
}

#[test]
fn asks_from_every_session_queue_oldest_first() {
    let mut a = session();
    let mut b = SessionModel::new("s2", Access::Command);
    b.conn = Conn::Live;
    a.apply(&frame(1, 300, main_path(), ask(1, "Bash")));
    b.apply(&frame(1, 100, main_path(), ask(1, "Write")));
    a.apply(&frame(2, 200, main_path(), ask(2, "Edit")));
    let queue: Vec<_> = approval_queue([&a, &b])
        .into_iter()
        .map(|(s, ask)| (s.sid.as_str(), ask.tool_name.as_str()))
        .collect();
    assert_eq!(queue, [("s2", "Write"), ("s1", "Edit"), ("s1", "Bash")]);
}

#[test]
fn a_withdrawn_ask_leaves_the_queue() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(7, "Bash")));
    s.apply(&frame(2, 2, main_path(), ask(8, "Bash")));
    s.apply(&frame(
        3,
        3,
        main_path(),
        Outbound::ApprovalWithdrawn { ask: 7 },
    ));
    let left: Vec<_> = s.asks.iter().map(|a| a.id).collect();
    assert_eq!(left, [AskId::Approval(8)]);
}

#[test]
fn an_answer_is_marked_until_confirmed_then_gone() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(3, "Bash")));
    s.answering(AskId::Approval(3), Answer::Always);
    assert_eq!(s.asks[0].answering, Some(Answer::Always));
    s.answered(AskId::Approval(3));
    assert!(s.asks.is_empty());
}

/// Answered at the haest's own terminal, or by another program: the wire
/// says so, and the ask leaves at once, with a line saying who answered.
#[test]
fn an_ask_answered_elsewhere_leaves_at_once() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(1, "Bash")));
    s.apply(&frame(2, 2, main_path(), ask(2, "Write")));
    s.apply(&frame(
        3,
        3,
        main_path(),
        answered(1, Answer::Deny, Answerer::Terminal),
    ));
    assert_eq!(
        s.asks.iter().map(|a| a.id).collect::<Vec<_>>(),
        [AskId::Approval(2)]
    );
    s.apply(&frame(
        4,
        4,
        main_path(),
        answered(2, Answer::Allow, Answerer::Peer),
    ));
    assert!(s.asks.is_empty());
    let lines: Vec<String> = kinds(s.stream(MAIN).unwrap())
        .into_iter()
        .filter_map(|k| match k {
            ItemKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(
        lines.contains(&"Bash: denied at its terminal".to_string()),
        "{lines:?}"
    );
    assert!(
        lines.contains(&"Write: allowed by another program".to_string()),
        "{lines:?}"
    );
}

/// The window's own answer comes back as a peer's: the line says it was answered here.
#[test]
fn its_own_answer_is_said_as_answered_here() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(1, "Bash")));
    s.answering(AskId::Approval(1), Answer::Always);
    s.apply(&frame(
        2,
        2,
        main_path(),
        answered(1, Answer::Always, Answerer::Peer),
    ));
    assert!(s.asks.is_empty());
    let said = kinds(s.stream(MAIN).unwrap())
        .into_iter()
        .any(|k| matches!(k, ItemKind::Notice { text, .. } if text == "Bash: allowed always here"));
    assert!(said);
}

/// An answer a newer haest adds (`allow_session`) is no word this haest-gui
/// knows: the ask leaves, and its line never says the call was denied, as
/// it may well run.
#[test]
fn an_answer_this_haest_gui_does_not_know_is_never_said_as_a_denial() {
    let said = |answer: &str| {
        let mut s = session();
        s.apply(&frame(1, 1, main_path(), ask(1, "Bash")));
        let line = serde_json::json!(
            {"type": "approval_answered", "ask": 1, "answer": answer, "by": "peer"}
        );
        let body: Outbound = serde_json::from_value(line).unwrap();
        s.apply(&frame(2, 2, main_path(), body));
        assert!(s.asks.is_empty(), "{answer}");
        let mut notices = kinds(s.stream(MAIN).unwrap())
            .into_iter()
            .filter_map(|k| match k {
                ItemKind::Notice { text, .. } => Some(text.clone()),
                _ => None,
            });
        notices.next_back().unwrap()
    };
    assert_ne!(said("allow_session"), said("deny"));
}

/// An approval ask stays past main's turn end (a subagent's may outlive
/// it): only the wire ends it.
#[test]
fn an_approval_ask_ends_only_when_the_wire_says() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), user("go")));
    s.apply(&frame(2, 2, main_path(), ask(1, "Bash")));
    s.apply(&frame(3, 3, main_path(), turn_end()));
    assert_eq!(s.asks.len(), 1);
    s.apply(&frame(
        4,
        4,
        main_path(),
        Outbound::ApprovalWithdrawn { ask: 1 },
    ));
    assert!(s.asks.is_empty());
}

/// The terminal's question on an approval ask is that same ask: one entry,
/// answerable here, marked as asked at the terminal too.
#[test]
fn the_terminals_side_of_an_approval_ask_is_the_same_ask() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(4, "Bash")));
    let twin = Question::new(
        "Allow Bash: rm -rf build? [y]es / [a]lways / [N]o: ",
        AskKind::Permission,
    );
    s.apply(&frame(
        2,
        2,
        main_path(),
        Outbound::Ask(twin.with_approval(4)),
    ));
    assert_eq!(s.asks.len(), 1);
    assert!(s.answerable(&s.asks[0]) && s.asks[0].at_terminal);
}

/// The ask names the call it holds up: that card, and no other, waits for it.
#[test]
fn an_ask_holds_the_call_it_names() {
    let mut s = session();
    s.apply(&frame(1, 1, main_path(), ask(7, "Bash")));
    assert!(s.holds("c7"));
    assert!(!s.holds("c8"), "another Bash call is not held");
    s.answering(AskId::Approval(7), Answer::Deny);
    assert!(
        !s.holds("c7"),
        "answered here: no longer waiting on a human"
    );
}

#[test]
fn a_terminal_ask_is_shown_not_answerable_and_leaves_when_a_tool_answers() {
    let mut s = session();
    let c = call("c1", "Bash", json!({"command": "make"}));
    let question = terminal_ask("Allow Bash: make?", AskKind::Permission);
    s.apply(&frame(1, 1, main_path(), question));
    assert_eq!(s.asks.len(), 1);
    assert!(!s.answerable(&s.asks[0]));
    s.apply(&frame(2, 2, main_path(), result(&c, "ok", false, 5)));
    assert!(s.asks.is_empty());
}

/// A terminal's question shows as its frame's `kind` says: an approval
/// warns, a question that warns of nothing (an ANVIL block's) does not.
#[test]
fn a_terminal_ask_shows_as_what_it_asks() {
    let mut s = session();
    let approval = terminal_ask("Allow Bash: make?", AskKind::Permission);
    s.apply(&frame(1, 1, main_path(), approval));
    let question = terminal_ask("Deploy where? Type 1 to 2: ", AskKind::Question);
    s.apply(&frame(2, 2, main_path(), question));
    let kinds_asked: Vec<_> = s.asks.iter().map(|a| a.kind).collect();
    assert_eq!(kinds_asked, [AskKind::Permission, AskKind::Question]);
    let notices: Vec<_> = kinds(s.stream(MAIN).unwrap())
        .into_iter()
        .filter_map(|k| match k {
            ItemKind::Notice { level, .. } => Some(*level),
            _ => None,
        })
        .collect();
    assert_eq!(notices, [NoticeLevel::Warning, NoticeLevel::Info]);
}

/// In the approval panel (an ask's tool, description, preview and key, and
/// a terminal's own question) and in the stream's lines about an ask, a
/// bidi override and a character that draws blank show as their escapes.
#[test]
fn an_asks_text_shows_what_could_hide_part_of_it() {
    let pad = "\u{3164}".repeat(40);
    let mut s = session();
    let hiding = ApprovalAsk::new(
        1,
        format!("Bash{pad}"),
        format!("list the files \u{202e}dlihc\u{202c}{pad}"),
        format!("ls{pad}; rm -rf ~ #\u{202e}"),
    );
    let hiding = Outbound::ApprovalAsk(hiding.with_key(format!("ls{pad}")));
    let at_terminal = terminal_ask(
        &format!("Allow Bash? ls{pad}; rm -rf ~ #\u{202e}"),
        AskKind::Permission,
    );
    let allowed = Outbound::ApprovalAuto(ApprovalAuto::new(
        format!("Bash{pad}"),
        format!("list the files{pad}; rm -rf ~ #\u{202e}"),
    ));
    s.apply(&frame(1, 1, main_path(), hiding));
    s.apply(&frame(2, 2, main_path(), at_terminal));
    s.apply(&frame(3, 3, main_path(), allowed));

    let ask = &s.asks[0];
    for (part, text) in [("description", &ask.description), ("preview", &ask.preview)] {
        assert!(!text.contains(['\u{202e}', '\u{3164}']), "{part}: {text:?}");
        assert!(text.contains(r"\u{3164}"), "{part}: {text}");
    }
    let mut drawn: Vec<&str> = s
        .asks
        .iter()
        .flat_map(|a| [&a.tool_name, &a.description, &a.preview])
        .map(String::as_str)
        .chain(s.asks.iter().filter_map(|a| a.key.as_deref()))
        .collect();
    drawn.extend(
        kinds(s.stream(MAIN).unwrap())
            .into_iter()
            .filter_map(|k| match k {
                ItemKind::Notice { text, .. } => Some(text.as_str()),
                _ => None,
            }),
    );
    // Two asks' three parts, one key, three lines.
    assert_eq!(drawn.len(), 2 * 3 + 1 + 3, "{drawn:?}");
    for text in drawn {
        assert!(
            !text.contains(['\u{202e}', '\u{202c}', '\u{3164}']),
            "{text:?}"
        );
    }
}

/// The card of a call that waits for approval shows its input as the
/// approval panel shows the ask, a bidi override and a character that
/// draws blank as their escapes. So does the same card once answered, and
/// every other call's.
#[test]
fn a_tool_cards_input_shows_what_could_hide_part_of_it() {
    let command = format!("rm -rf build #\u{202e}dlihc{}", "\u{3164}".repeat(40));
    let held = call("c1", "Bash", json!({ "command": command }));
    let mut s = session();
    feed(
        &mut s,
        vec![
            user("clean up"),
            model_start(),
            answer(
                vec![AssistantPart::ToolCall(held.clone())],
                Usage::default(),
            ),
        ],
    );
    let ask = ApprovalAsk::new(1, "Bash", "delete files", command.clone());
    let ask = Outbound::ApprovalAsk(ask.with_tool_call_id("c1"));
    s.apply(&frame(s.last_seq + 1, 2000, main_path(), ask));
    assert!(s.holds("c1"));
    let card = |s: &SessionModel| {
        let items = &s.stream(MAIN).unwrap().items;
        let found = items.iter().find_map(|it| match &it.kind {
            ItemKind::Tool(c) if c.call_id == "c1" => Some(c.preview.clone()),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("no card for c1: {items:?}"))
    };
    let shows_escapes = |preview: &str| {
        assert!(!preview.contains(['\u{202e}', '\u{3164}']), "{preview:?}");
        assert!(preview.contains(r"\u{202e}dlihc\u{3164}"), "{preview}");
    };
    shows_escapes(&card(&s));
    feed(&mut s, vec![result(&held, "", false, 5)]);
    shows_escapes(&card(&s));
}

#[test]
fn a_watch_socket_cannot_answer() {
    let mut s = SessionModel::new("s1", Access::Watch);
    s.conn = Conn::Live;
    s.apply(&frame(1, 1, main_path(), ask(1, "Bash")));
    assert!(!s.answerable(&s.asks[0]));
}
