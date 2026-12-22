//! `haest attach` with `ui = "tui"`: the pane comes up before anything of
//! the session is drawn.

use super::*;
use crate::support::pty::sized;

/// In the pane, the turns that ran before attaching are drawn each row
/// from its start. The pane's start holds the terminal raw while it asks
/// the terminal about itself; a row drawn then ends in a bare line feed,
/// and the next starts where it stopped (a staircase).
#[test]
fn the_pane_draws_what_ran_before_each_row_from_its_start() {
    let home = Home::new("attach-pane");
    let dir = ControlDir::new("atpane");
    let model = FakeModel::new([
        Reply::Text("the first answer".into()),
        Reply::Text("the second answer".into()),
    ]);
    home.serve(&model);
    let (bg, _) = Background::start(&home, &dir, &["question one"]);
    let mut peer = Peer::connect(&dir, &bg.sid);
    let id = peer.send(json!({"type": "turn", "text": "question two"}));
    peer.reply(&id);
    idle_with(&dir, &bg.sid, 4);

    let (mut pty, end) = sized(80, 24);
    let mut command = terminal_command(&home, &dir, &["attach", bg.id()], &end);
    let mut child = Reaped(command.env("HAEST_UI", "tui").spawn().unwrap());
    let asked = |q: &'static str| move |s: &str| s.contains(q);
    assert!(
        pty.wait_for(Duration::from_secs(30), asked("\x1b[c")),
        "the pane never asked about the keyboard:\n{:?}",
        pty.screen()
    );
    // A terminal slow to answer: a haest that draws while it waits has
    // drawn the turns by now (it waits 2 s for the answer).
    let _ = pty.wait_for(Duration::from_secs(1), asked("the second answer"));
    pty.type_keys("\x1b[?62c");
    assert!(
        pty.wait_for(Duration::from_secs(10), asked("\x1b[6n")),
        "the pane never asked where the cursor is:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[3;1R");
    prompt_after(&pty, "the second answer");
    let screen = pty.screen();
    // One right after a move to a row's start scrolls a region of the
    // screen: the drawing's own, and no row's end.
    let bare = screen.match_indices('\n').find(|(at, _)| {
        let before = &screen[..*at];
        !before.ends_with('\r') && !before.ends_with(";1H")
    });
    assert!(
        bare.is_none(),
        "a row ends in a bare line feed:\n{screen:?}"
    );
    pty.type_keys("/detach\r");
    assert!(child.exits(EXIT_WAIT), "{}", pty.screen());
}
