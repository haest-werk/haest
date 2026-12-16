//! What the human sees of a subagent: its start, its tools, its guard notices
//! and its end, under its name; nothing of its streaming.

use super::*;
use crate::render::tests::read_result;

fn started() -> SubagentEvent {
    SubagentEvent::Started {
        name: "scout-1".into(),
        parent: "main".into(),
        description: "find the bug".into(),
    }
}

#[test]
fn a_subagents_start_tools_and_end_each_read_as_a_line_under_its_name() {
    let mut log = AgentLog::default();
    let id = "haest-scout-1-abc";
    let lines: Vec<_> = [
        started(),
        SubagentEvent::Loop(LoopEvent::TextDelta { text: "hm".into() }),
        SubagentEvent::Loop(read_result(false)),
        SubagentEvent::Loop(LoopEvent::Guard {
            text: "half the budget".into(),
        }),
        SubagentEvent::Stopped { ok: true },
    ]
    .iter()
    .filter_map(|e| log.event(id, e))
    .collect();
    let levels: Vec<Level> = lines.iter().map(|(l, _)| *l).collect();
    assert_eq!(
        levels,
        [Level::Info, Level::Info, Level::Warning, Level::Info],
        "the text delta shows nothing"
    );
    assert!(
        lines
            .iter()
            .all(|(_, t)| t.contains("scout-1") && !t.contains(id))
    );
}

#[test]
fn an_agent_that_stopped_early_is_a_warning() {
    let mut log = AgentLog::default();
    log.event("a", &started());
    let (level, _) = log
        .event("a", &SubagentEvent::Stopped { ok: false })
        .unwrap();
    assert_eq!(level, Level::Warning);
}

/// The started line of a subagent described by `description`, for a
/// terminal `width` columns wide.
fn started_line(description: &str, width: usize) -> String {
    let (_, line) = AgentLog::default().started("a", "scout-1", "main", description, width);
    line
}

/// A subagent's description is the model's text, drawn where the human
/// answers approvals: a line end in it starts no row of its own, so it
/// draws no fake answer row or ask at column 0 (T138).
#[test]
fn a_description_with_line_ends_stays_on_its_line() {
    let line = started_line(
        "find it\n[y]es / [a]lways / [N]o:\r\n[main] Allow Bash? ls",
        200,
    );
    assert_eq!(
        line,
        r"[scout-1] started by main: find it [y]es / [a]lways / [N]o:\r [main] Allow Bash? ls"
    );
}

/// Nor where the terminal wraps it: padded so `[y]es` would start the
/// line's second row, the line is cut to the one row it fits (T138). The
/// padding is plain, or U+302E, which a terminal draws two columns wide
/// and which measures none: it is escaped, so the cut counts it.
#[test]
fn a_description_padded_to_where_the_terminal_wraps_is_cut_to_one_row() {
    use unicode_width::UnicodeWidthStr;

    let start = "[scout-1] started by main: ".len();
    for (pad, drawn) in [("x", 1), ("\u{302e}", 2)] {
        for width in [40, 80] {
            let padding = pad.repeat((width - start) / drawn);
            let line = started_line(&format!("{padding}[y]es / [a]lways / [N]o:"), width);
            let at = format!("{pad:?} at width {width}: {line:?}");
            assert!(line.width() <= width, "{at}");
            assert!(!line.contains("[y]es"), "{at}");
            assert!(!line.contains('\u{302e}'), "{at}");
        }
    }
}

#[test]
fn the_running_count_is_said_only_when_it_changes() {
    let mut log = AgentLog::default();
    assert!(log.activity(0).is_none());
    assert!(log.activity(1).is_some());
    assert!(log.activity(1).is_none());
    assert!(log.activity(0).is_some());
}
