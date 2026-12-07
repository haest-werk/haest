//! What of an ask's text, and of the card of the call it holds up, shows
//! as its escape.

use super::*;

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
    let at_terminal = Outbound::Ask(Question::new(
        format!("Allow Bash? ls{pad}; rm -rf ~ #\u{202e}"),
        AskKind::Permission,
    ));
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

/// An ask's tool name, description and key, the terminal's own question,
/// and the stream's lines about asks count their padding as the preview
/// does: each holds the command, and 3000 Hangul fillers in it never push
/// the rest out of sight, neither as they are nor as their escapes.
#[test]
fn an_asks_text_counts_its_padding() {
    let pad = "\u{3164}".repeat(3000);
    let command = format!("ls{pad}; rm -rf ~");
    let mut s = session();
    let ask = ApprovalAsk::new(
        1,
        format!("Bash{pad}"),
        format!("run {command}"),
        command.clone(),
    );
    let ask = Outbound::ApprovalAsk(ask.with_key(command.clone()));
    let at_terminal = Outbound::Ask(Question::new(
        format!("Allow Bash? {command}"),
        AskKind::Permission,
    ));
    let allowed = Outbound::ApprovalAuto(ApprovalAuto::new("Bash", format!("run {command}")));
    s.apply(&frame(1, 1, main_path(), ask));
    s.apply(&frame(2, 2, main_path(), at_terminal));
    s.apply(&frame(3, 3, main_path(), allowed));

    let mut drawn: Vec<&str> = s
        .asks
        .iter()
        .flat_map(|a| [&a.tool_name, &a.description])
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
    // Two asks' two parts (the terminal's names no tool), one key, three lines.
    assert_eq!(drawn.len(), 2 * 2 + 1 + 3, "{drawn:?}");
    for text in drawn.into_iter().filter(|t| !t.is_empty()) {
        assert!(text.chars().count() < 120, "{text}");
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
    assert!(s.holds(CallKey {
        agent: MAIN,
        call_id: "c1"
    }));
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
        assert!(
            preview.contains(r"\u{202e}dlihc⟨40 × \u{3164}⟩"),
            "{preview}"
        );
    };
    shows_escapes(&card(&s));
    feed(&mut s, vec![result(&held, "", false, 5)]);
    shows_escapes(&card(&s));
}

/// What others wrote, drawn beyond an ask: a subagent's name and task (its
/// row in the stream, and in the Agents tab), a tool's name and the title
/// its result gave itself (its card, its timeline bar), and a notice (a
/// provider's error body, a mod's words). A bidi override and padding that
/// draws blank show as their escapes, the padding counted.
#[test]
fn what_others_wrote_shows_what_could_hide_part_of_it() {
    let pad = "\u{3164}".repeat(40);
    let mut s = session();
    let started = SubagentStarted::new(
        format!("reader\u{202e}{pad}"),
        "main",
        format!("read \u{202e}{pad}"),
    );
    let started = Outbound::SubagentStarted(started);
    s.apply(&frame(1, 1, Path::subagent("a1"), started));
    let tool = call(
        "c1",
        &format!("Bash\u{202e}{pad}"),
        json!({"command": "make"}),
    );
    let mut done = result(&tool, "ok", false, 5);
    if let LoopEvent::ToolResult { output, .. } = &mut done {
        output.title = Some(format!("Ran \u{202e}{pad}"));
    }
    let called = answer(
        vec![AssistantPart::ToolCall(tool.clone())],
        Usage::default(),
    );
    feed(&mut s, vec![user("go"), model_start(), called, done]);
    let notice = Outbound::Notice {
        level: Level::Warning,
        text: format!("quota \u{202e}{pad}"),
    };
    s.apply(&frame(s.last_seq + 1, 9000, main_path(), notice));

    let mut drawn: Vec<String> = Vec::new();
    for item in &s.stream(MAIN).unwrap().items {
        match &item.kind {
            ItemKind::Agent {
                name, description, ..
            } => drawn.extend([name.clone(), description.clone()]),
            ItemKind::Tool(card) => drawn.extend([card.name.clone(), card.title.clone().unwrap()]),
            ItemKind::Notice { text, .. } => drawn.push(text.clone()),
            _ => {}
        }
    }
    let node = s.tree.get("a1").unwrap();
    drawn.extend([node.shown_name(), node.shown_description()]);
    let turn = s.timelines[MAIN].turns.last().unwrap();
    drawn.extend(turn.tools.iter().map(|bar| bar.name.clone()));
    assert_eq!(drawn.len(), 8, "{drawn:?}");
    for text in drawn {
        assert!(!text.contains(['\u{202e}', '\u{3164}']), "{text:?}");
        assert!(text.contains(r"\u{202e}"), "{text}");
    }
}

/// A provider's error body, as a failed model call's line and as why a turn
/// ended that no notice said (its call came before this window joined): a
/// bidi override and padding that draws blank show as their escapes, the
/// padding counted. The turn end the failed call causes shows no copy
/// (`a_failed_calls_text_reads_once`).
#[test]
fn a_providers_error_body_shows_what_could_hide_part_of_it() {
    let body = format!("quota \u{202e}{}", "\u{3164}".repeat(40));
    let LoopEvent::Assistant { mut message } = answer(vec![], Usage::default()) else {
        unreachable!("an answer is an Assistant event")
    };
    message.stop_reason = StopReason::Error;
    message.error_message = Some(body.clone());
    let ended = || {
        let end = haest::core::TurnOutcome::error(StopReason::Error, body.clone());
        LoopEvent::turn_end(end, Usage::default(), 0)
    };
    let mut s = session();
    let failed = LoopEvent::Assistant { message };
    feed(&mut s, vec![user("go"), model_start(), failed, ended()]);
    feed(&mut s, vec![user("again"), ended()]);

    let (mut notices, mut ends) = (Vec::new(), Vec::new());
    for kind in kinds(s.stream(MAIN).unwrap()) {
        match kind {
            ItemKind::Notice { text, .. } => notices.push(text.as_str()),
            ItemKind::TurnEnd(end) => ends.extend(end.error.as_deref()),
            _ => {}
        }
    }
    assert_eq!((notices.len(), ends.len()), (1, 1), "{notices:?} {ends:?}");
    for text in notices.into_iter().chain(ends) {
        assert!(!text.contains(['\u{202e}', '\u{3164}']), "{text:?}");
        assert!(text.contains(r"\u{202e}"), "{text}");
        assert!(text.chars().count() < 60, "{text}");
    }
}
