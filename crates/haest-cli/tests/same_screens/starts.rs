//! How a terminal meets the conversation: the welcome, the sandbox, what
//! `/help` says, and a terminal that attaches once turns have run.

use crate::{
    both_ways, in_both_uis, same_screens,
    support::{
        Reply,
        two_ways::{Setup, Ui, Way, screen::assert_same},
    },
};

/// The screen before any key: what greets the human, and the prompt.
fn the_welcome(ui: Ui) {
    let [one, two] = both_ways("welcome", ui, &Setup::default(), |run| {
        run.idle_showing("");
    });
    assert_same(&one, &two);
}
in_both_uis!(
    the_welcome,
    line #[ignore = "NEW: attach draws no banner (version, model, workspace, directory); it says `Attached to <id> (session <id>, local:m)` and its own help line (G17 (7))"],
    tui #[ignore = "NEW: attach draws no banner (version, model, workspace, directory); it says `Attached to <id> (session <id>, local:m)` and its own help line (G17 (7))"]
);

/// The sandbox asked for: one process starts in it; a background session
/// refuses it (D71), so there is nothing to attach to.
fn the_sandbox(ui: Ui) {
    let setup = Setup {
        sandbox: true,
        ..Setup::default()
    };
    let [one, two] = both_ways("sandbox", ui, &setup, |run| match run.way {
        Way::OneProcess => run.idle_showing("sandbox"),
        Way::Attached => run.exited(),
    });
    assert_same(&one, &two);
}
in_both_uis!(
    the_sandbox,
    line #[ignore = "G17 (7): the sandbox (refused in a background session)"],
    tui #[ignore = "G17 (7): the sandbox (refused in a background session)"]
);

/// `/help`: the session's commands, and the keys this terminal takes.
fn help(ui: Ui) {
    same_screens("help", ui, &Setup::default(), |run| {
        run.keys("/help\r");
        run.idle_showing("Commands:");
    });
}
in_both_uis!(
    help,
    line #[ignore = "G17 (7): the help line (attach: `Here: Ctrl+D or /detach leaves the session running, ...` before the session's commands; one process: `In this terminal: /expand ...; /theme ...` after them)"],
    tui #[ignore = "G17 (7): the help line (attach: `Here: Ctrl+D or /detach leaves the session running, ...` before the session's commands; one process: `In this terminal: /expand ...; /theme ...` after them)"]
);

/// Two turns, then a terminal that comes to the conversation (attached: a
/// new one attaches, the first detached; one process: the same terminal)
/// shows them, with `event_ring` frames kept for it.
fn attach_after_turns(ui: Ui, event_ring: &'static str) {
    let setup = Setup {
        script: vec![
            Reply::Text("The first answer.".into()),
            Reply::Text("The second answer.".into()),
        ],
        args: vec!["--event-ring", event_ring],
        ..Setup::default()
    };
    // A name of its own per ring: the cases run at once, each in its home.
    let name = format!("after-turns-{event_ring}");
    same_screens(&name, ui, &setup, |run| {
        run.keys("first question\r");
        run.idle_after(1);
        run.keys("second question\r");
        run.idle_after(2);
        run.attach_again();
        // The last turn, whole: whether the first is there too is what the
        // screens say.
        run.idle_after_reply("The second answer.");
    });
}

/// [`attach_after_turns`] with the ring at its default: all of both turns
/// is kept.
fn attach_after_two_turns(ui: Ui) {
    attach_after_turns(ui, "5000");
}
in_both_uis!(
    attach_after_two_turns,
    line,
    tui #[ignore = "NEW: attach in the pane draws the turns it catches up on in a staircase (rows end in a bare LF): the follow task writes them while crossterm holds the terminal raw (OPOST off) for the pane's keyboard query, which Tui::start asks before it takes the renderer's lock"]
);

/// [`attach_after_turns`] with a ring that keeps a few frames: the first
/// turn fell out of it, as a long conversation's older turns do.
fn attach_after_a_long_conversation(ui: Ui) {
    attach_after_turns(ui, "6");
}
in_both_uis!(
    attach_after_a_long_conversation,
    line #[ignore = "G17 (8) / T24: attach paints from the ring alone (`Events { after: 0 }`), no `History` first: older turns are a gap"],
    tui #[ignore = "G17 (8) / T24: attach paints from the ring alone (`Events { after: 0 }`), no `History` first: older turns are a gap (and the staircase of attach_after_two_turns::tui)"]
);
