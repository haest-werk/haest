//! A line typed in the pane while a turn runs goes to the conversation at
//! once (T68): counted in the status row until it lands, it joins the turn
//! at its next step, or with `queued_input = "after_turn"` runs as a turn
//! of its own once the turn ended. Stopping the turn before it landed puts
//! it back in the composer (`ways_out.rs`).

use super::{support::reaped::Watched, *};

/// The tool `child`'s turn runs, waiting for the file `go` (`until [ -e
/// go ]`), once the pane shows it: then the pane knows the turn runs, and
/// a line typed goes to the conversation at once; before, it would wait
/// in the pane for the next read, and run as a turn of its own.
pub(super) fn waiting_for_go(pty: &Pty, child: &Reaped) -> Watched {
    let tool = tool_running(child, "until");
    let running = pty.drawn(0, Duration::from_secs(30), |s| {
        shown(s).contains("until [ -e go ]")
    });
    assert!(
        running,
        "the pane never showed the tool:\n{}",
        shown(&pty.screen())
    );
    tool
}

/// Waits until the conversation holds "typed ahead", counted in the
/// status row: before that, the turn's next step can come first, and the
/// line lands at the step after.
pub(super) fn typed_ahead_counted(pty: &Pty) {
    let counted = pty.wait_for(Duration::from_secs(30), |s| {
        shown(s).contains("queued  typed ahead")
    });
    assert!(counted, "never counted:\n{}", shown(&pty.screen()));
}

/// haest in the pane in `home`, with bash, over `model`: a turn waits on
/// the file `go` in the workspace, and "typed ahead" is typed while its
/// tool runs and seen counted in the status row; then `go` is made, and
/// the screen is waited for until it shows `answer`. What it shows then.
fn typed_while_the_tool_runs(home: &Home, model: &FakeModel, answer: &str) -> String {
    home.serve(model);
    let (mut pty, end) = sized(80, 24);
    let child = haest_in_the_pane(home, &["--tools", "bash"], &end);
    answer_the_panes_questions(&mut pty);
    pty.type_keys("wait for go\r");
    let _tool = waiting_for_go(&pty, &child);
    pty.type_keys("typed ahead\r");
    typed_ahead_counted(&pty);
    std::fs::File::create(home.0.join("w/go")).unwrap();
    let answered = pty.wait_for(Duration::from_secs(30), |s| {
        let rows = shown(s);
        rows.contains(answer) && !rows.contains("waiting")
    });
    let rows = shown(&pty.screen());
    assert!(answered, "no answer, or still counted:\n{rows}");
    rows
}

/// What the model's call `n` sent as the human's: its user messages' text.
fn users_in(asked: &[Value], n: usize) -> String {
    let messages = asked[n]["messages"].as_array().into_iter().flatten();
    let users = messages.filter(|m| m["role"] == "user");
    users.map(|m| m["content"].to_string()).collect()
}

/// By default the line joins the running turn: the model's next call, in
/// the same turn, reads it after the tool's result; the transcript shows
/// it, as the human's, above the answer to it, and nothing waits after.
#[test]
fn a_line_sent_mid_turn_is_counted_then_joins_the_turn() {
    let home = Home::new("tui-steered");
    let model = FakeModel::new([
        bash("until [ -e go ]; do sleep 0.05; done"),
        Reply::Text("answered the typed line".into()),
    ]);
    let rows = typed_while_the_tool_runs(&home, &model, "answered the typed line");
    let (line, answer) = (rows.find("❯ typed ahead"), rows.find("answered the typed"));
    assert!(line < answer && line.is_some(), "not in order:\n{rows}");
    let asked = model.requests();
    assert_eq!(asked.len(), 2, "one turn: {asked:?}");
    assert!(users_in(&asked, 1).contains("typed ahead"), "{asked:?}");
}

/// With `queued_input = "after_turn"` the line still goes at once and is
/// counted, but the running turn does not read it: it runs as a turn of
/// its own once the first ended (the old wait).
#[test]
fn after_turn_a_line_sent_mid_turn_runs_as_its_own_turn() {
    let home = Home::new("tui-after-turn");
    let config = home.0.join(".config/haest/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(config, "queued_input = \"after_turn\"\n").unwrap();
    let model = FakeModel::new([
        bash("until [ -e go ]; do sleep 0.05; done"),
        Reply::Text("first done".into()),
        Reply::Text("the typed line ran".into()),
    ]);
    let rows = typed_while_the_tool_runs(&home, &model, "the typed line ran");
    let (first, line) = (rows.find("first done"), rows.find("❯ typed ahead"));
    assert!(first < line && first.is_some(), "not in order:\n{rows}");
    let asked = model.requests();
    assert_eq!(asked.len(), 3, "two turns: {asked:?}");
    assert!(!users_in(&asked, 1).contains("typed ahead"), "{asked:?}");
    assert!(users_in(&asked, 2).contains("typed ahead"), "{asked:?}");
}
