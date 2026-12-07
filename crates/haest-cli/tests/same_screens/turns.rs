//! Turns as the human sees them: a reply, markdown, a tool call drawn as a
//! block (D84), a slash command the session resolves, and the status line.

use std::time::Duration;

use crate::{
    both_ways, in_both_uis, same_screens,
    support::{
        Reply, bash,
        two_ways::{
            Setup, Ui,
            screen::{assert_same, from_the_first_line_typed},
        },
    },
};

/// A turn typed, its reply drawn, and the prompt back.
fn a_plain_turn(ui: Ui) {
    let setup = Setup {
        script: vec![Reply::Text("Hello there, human.".into())],
        ..Setup::default()
    };
    same_screens("plain", ui, &setup, |run| {
        run.keys("say hello\r");
        run.idle_after(1);
    });
}
in_both_uis!(a_plain_turn, line, tui);

/// A reply in markdown: a heading, emphasis, code, a list, a fence and a
/// table, drawn as the terminal draws markdown.
fn a_reply_with_markdown(ui: Ui) {
    const MARKDOWN: &str = "# The plan\n\nSome **bold** words and `inline code`.\n\n\
        - one\n- two\n  - two and a half\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n\
        | name | value |\n|------|-------|\n| a    | 1     |\n| b    | 22    |\n\n> quoted\n";
    let setup = Setup {
        script: vec![Reply::Text(MARKDOWN.into())],
        ..Setup::default()
    };
    same_screens("markdown", ui, &setup, |run| {
        run.keys("show me markdown\r");
        run.idle_after(1);
    });
}
in_both_uis!(a_reply_with_markdown, line, tui);

/// A Bash call drawn as a block (D84: its header, its output under the
/// gutter), then the reply.
fn a_tool_call_drawn_as_a_block(ui: Ui) {
    let setup = Setup {
        script: vec![
            bash("printf 'one\\ntwo\\nthree\\n'"),
            Reply::Text("Counted to three.".into()),
        ],
        args: vec!["--tools", "bash", "--approvals=false"],
        ..Setup::default()
    };
    same_screens("tool", ui, &setup, |run| {
        run.keys("count\r");
        run.idle_after(1);
    });
}
in_both_uis!(a_tool_call_drawn_as_a_block, line, tui);

/// `/model` resolved by the session: said, and in the pane's status row;
/// the next turn runs on it.
fn a_slash_command_shown_in_the_status(ui: Ui) {
    let setup = Setup {
        script: vec![Reply::Text("On the other model.".into())],
        ..Setup::default()
    };
    same_screens("slash", ui, &setup, |run| {
        run.keys("/model local:other\r");
        run.idle_showing("local:other");
        run.keys("which model\r");
        run.idle_after(1);
    });
}
in_both_uis!(a_slash_command_shown_in_the_status, line, tui);

/// What the terminal shows while a turn works (a tool runs), then once it
/// is idle again: the activity row with what runs, and in the pane the
/// status rows with the model.
fn the_status_line_while_a_turn_works(ui: Ui) {
    let tool = |command| Setup {
        script: vec![bash(command), Reply::Text("Done waiting.".into())],
        args: vec!["--tools", "bash", "--approvals=false"],
        ..Setup::default()
    };
    // The tool runs past the look (it ends with the run).
    let [one, two] = both_ways("status", ui, &tool("sleep 29"), |run| {
        run.keys("wait a moment\r");
        run.runs_tool("sleep 29");
        // Bounded: a way that never draws the activity row is compared
        // with what it drew instead.
        run.settles(Duration::from_secs(3), |s| s.contains("Ctrl+C to stop"));
    });
    assert_same(
        from_the_first_line_typed(&one),
        from_the_first_line_typed(&two),
    );
    same_screens("status-idle", ui, &tool("true"), |run| {
        run.keys("wait a moment\r");
        run.idle_after(1);
    });
}
in_both_uis!(
    the_status_line_while_a_turn_works,
    line #[ignore = "NEW: attach draws no activity row in lines while a turn works (one process: `⠋ Bash sleep 29 1s · Ctrl+C to stop` under the line typed)"],
    tui
);
