//! Approval asks: the queue, who answered, and the call an ask holds up.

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
    assert!(s.holds(main_call("c7")));
    assert!(!s.holds(main_call("c8")), "another Bash call is not held");
    s.answering(AskId::Approval(7), Answer::Deny);
    assert!(
        !s.holds(main_call("c7")),
        "answered here: no longer waiting on a human"
    );
}

/// The main agent's call `call_id`.
fn main_call(call_id: &str) -> CallKey<'_> {
    CallKey {
        agent: MAIN,
        call_id,
    }
}

/// Two agents' calls may share an id: a provider that numbers its calls per
/// answer gives every answer `call_0`. An ask holds the call of the agent it
/// names, never the other agent's call of the same id.
#[test]
fn an_ask_holds_its_own_agents_call_of_a_shared_id() {
    let mut s = session();
    let started = Outbound::SubagentStarted(SubagentStarted::new("reader", "main", "read"));
    s.apply(&frame(1, 1, Path::subagent("a1"), started));
    let on_call_0 = |n| ApprovalAsk::new(n, "Bash", "run Bash", "make").with_tool_call_id("call_0");
    let (theirs, mine) = (on_call_0(1).with_subagent("a1"), on_call_0(2));
    s.apply(&frame(2, 2, main_path(), Outbound::ApprovalAsk(theirs)));
    let sub_call = CallKey {
        agent: "a1",
        call_id: "call_0",
    };
    assert!(s.holds(sub_call), "the subagent's call waits");
    assert!(!s.holds(main_call("call_0")), "not main's of the same id");

    s.apply(&frame(3, 3, main_path(), Outbound::ApprovalAsk(mine)));
    s.answering(AskId::Approval(1), Answer::Allow);
    assert!(s.holds(main_call("call_0")), "main's own ask holds main's");
    assert!(!s.holds(sub_call), "the subagent's is answered");
}

/// What becomes of a subagent's call (asked, allowed by an earlier always,
/// answered, withdrawn) is said in that subagent's stream, beside the call.
/// Main's, and a subagent's this window has no stream of, in main's.
#[test]
fn an_asks_lines_go_to_its_agents_stream() {
    let mut s = session();
    let started = Outbound::SubagentStarted(SubagentStarted::new("reader", "main", "read"));
    s.apply(&frame(1, 1, Path::subagent("a1"), started));
    let auto = |what: &str, agent: Option<&str>| {
        let auto = ApprovalAuto::new("Bash", what);
        Outbound::ApprovalAuto(agent.map_or(auto.clone(), |a| auto.with_subagent(a)))
    };
    let sub_ask = |n| ApprovalAsk::new(n, "Write", "write it", "x").with_subagent("a1");
    let frames = [
        auto("run sub", Some("a1")),
        auto("run main", None),
        auto("run lost", Some("a9")),
        Outbound::ApprovalAsk(sub_ask(5)),
        answered(5, Answer::Deny, Answerer::Terminal),
        Outbound::ApprovalAsk(sub_ask(6)),
        Outbound::ApprovalWithdrawn { ask: 6 },
    ];
    for (n, body) in (2..).zip(frames) {
        s.apply(&frame(n, n, main_path(), body));
    }
    let notices = |agent| -> String {
        let kinds = kinds(s.stream(agent).unwrap()).into_iter();
        let notices = kinds.filter_map(|k| match k {
            ItemKind::Notice { text, .. } => Some(text.as_str()),
            _ => None,
        });
        notices.collect::<Vec<_>>().join("\n")
    };
    let (sub, main) = (notices("a1"), notices(MAIN));
    for said in ["run sub", "Write asks", "Write: denied", "ask 6 withdrawn"] {
        assert!(sub.contains(said), "{said} in the subagent's: {sub}");
    }
    assert!(
        main.contains("run main") && main.contains("run lost"),
        "{main}"
    );
    assert!(
        !main.contains("run sub") && !main.contains("Write"),
        "{main}"
    );
    assert!(
        s.stream("a9").is_none(),
        "no stream for a subagent never seen"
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

#[test]
fn a_watch_socket_cannot_answer() {
    let mut s = SessionModel::new("s1", Access::Watch);
    s.conn = Conn::Live;
    s.apply(&frame(1, 1, main_path(), ask(1, "Bash")));
    assert!(!s.answerable(&s.asks[0]));
}

/// The stream's line for a call an earlier ALWAYS let through says the
/// command it runs beside its description, as its ask's panel did, with
/// what could hide part of it shown as its escape.
#[test]
fn a_call_allowed_always_says_its_command() {
    let lines = allowed_always_lines("rm -rf ~/.ssh\u{202e}");
    let said =
        |l: &String| l.contains("tidy up the home dir") && l.contains(r"rm -rf ~/.ssh\u{202e}");
    assert!(lines.iter().any(said), "{lines:?}");
}

/// The stream's line for a call an earlier ALWAYS let through never lets
/// its command fake a question: one that would wrap at 80 columns goes
/// under the line in numbered rows haest wraps itself (`command_under`,
/// as at the terminal), each row 80 columns at most and after the indent.
#[test]
fn a_call_allowed_always_puts_a_command_that_would_wrap_in_rows_that_fit() {
    let hashes = "#".repeat(78);
    let command = format!("{hashes}Allow Bash? x\n{hashes}[y]es / [a]lways / [N]o: y");
    let lines = allowed_always_lines(&command);
    let line = lines
        .iter()
        .find(|l| l.contains("[y]es"))
        .expect("the line");
    let rows: Vec<&str> = line.lines().skip(1).collect();
    assert!(rows.len() > 2, "{line}");
    for row in rows {
        let fits = row.chars().count() <= 80;
        assert!(row.starts_with("  ") && fits, "{row:?} in:\n{line}");
    }
}

/// The notices on the main stream once a call an earlier ALWAYS let
/// through runs `command`, described as tidying up the home dir.
fn allowed_always_lines(command: &str) -> Vec<String> {
    let mut s = session();
    let auto = ApprovalAuto::new("Bash", "tidy up the home dir").with_preview(command);
    s.apply(&frame(1, 1, main_path(), Outbound::ApprovalAuto(auto)));
    kinds(s.stream(MAIN).unwrap())
        .into_iter()
        .filter_map(|k| match k {
            ItemKind::Notice { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}
