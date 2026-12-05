//! What pads a command (a run of blank lines, of spaces) is counted, not
//! drawn: it never pushes the part that runs out of sight, in the approval
//! panel's box or on the call's one-line card.

use super::*;

/// What the padding hides in every preview below.
const PAYLOAD: &str = "rm -rf ~";

/// How many characters of `shown` come before [`PAYLOAD`]; None when it is
/// not shown at all.
fn before_payload(shown: &str) -> Option<usize> {
    shown.find(PAYLOAD).map(|at| shown[..at].chars().count())
}

/// The approval panel shows a preview in a short box you scroll: 300 blank
/// lines (or 3000 spaces) before the payload pushed it below the box's fold.
#[test]
fn a_padded_preview_shows_its_payload_in_the_panel() {
    let mut s = session();
    let previews = [
        format!("{}{PAYLOAD}", "\n".repeat(300)),
        format!("ls{}; {PAYLOAD}", " ".repeat(3000)),
    ];
    for (n, preview) in (1..).zip(previews) {
        let ask = ApprovalAsk::new(n, "Bash", "run it", preview);
        s.apply(&frame(n, n, main_path(), Outbound::ApprovalAsk(ask)));
    }
    assert_eq!(s.asks.len(), 2);
    for ask in &s.asks {
        let before = before_payload(&ask.preview);
        assert!(before.is_some_and(|n| n < 40), "{:?}", ask.preview);
    }
}

/// A call's card shows its command on one line, cut at its end: padding
/// between a harmless start and the payload cut the payload off.
#[test]
fn a_padded_command_shows_its_payload_on_its_card() {
    let commands = [
        format!("make{}{PAYLOAD}", "\n".repeat(300)),
        format!("ls{}; {PAYLOAD}", " ".repeat(300)),
    ];
    for command in commands {
        let mut s = session();
        let held = call("c1", "Bash", json!({ "command": command }));
        let answered = answer(vec![AssistantPart::ToolCall(held)], Usage::default());
        feed(&mut s, vec![model_start(), answered]);
        let card = kinds(s.stream(MAIN).unwrap())
            .into_iter()
            .find_map(|k| match k {
                ItemKind::Tool(c) => Some(c.preview.clone()),
                _ => None,
            })
            .unwrap();
        assert!(before_payload(&card).is_some(), "{card:?}");
    }
}
