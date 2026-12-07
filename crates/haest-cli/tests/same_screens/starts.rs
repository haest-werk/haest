//! How a terminal meets the conversation: the welcome, the sandbox, what
//! `/help` says, and a terminal that attaches once turns have run.

use crate::{
    in_both_uis, same_screens, same_whole_screens,
    support::{
        Reply,
        two_ways::{Setup, Ui},
    },
};

/// The screen before any key, once it is ready for one: what greets the
/// human, and the prompt.
fn the_welcome(ui: Ui) {
    same_whole_screens("welcome", ui, &Setup::default(), |_| {});
}
in_both_uis!(
    the_welcome,
    line #[ignore = "NEW: attach draws no banner (version, model, workspace, directory); it says `Attached to <id> (session <id> · local:m · $0.0000). Ctrl+D detaches and it goes on, /stop ends it, /help for more.`"],
    tui #[ignore = "NEW: attach draws no banner (version, model, workspace, directory); it says `Attached to <id> (session <id> · local:m · $0.0000). Ctrl+D detaches and it goes on, /stop ends it, /help for more.`"]
);

/// The sandbox asked for, and the screen it starts on. A background
/// session refuses it (D71): `haest --bg` fails, and there is nothing to
/// attach to.
fn the_sandbox(ui: Ui) {
    let setup = Setup {
        workspace: "sandbox",
        ..Setup::default()
    };
    same_whole_screens("sandbox", ui, &setup, |run| run.idle_showing("sandbox"));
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
    line #[ignore = "NEW: the turns match, but attach says it attached last (T24's first frame, src/attach/first.rs): `Attached to <id> (session <id> · local:m · $0.0000 · context 0.0% of 200.0k). Ctrl+D detaches ...` between the last turn and the prompt, where one process shows the prompt alone"],
    tui #[ignore = "NEW: the turns match, but attach says it attached last (T24's first frame, src/attach/first.rs): `Attached to <id> (session <id> · local:m · $0.0000 · context 0.0% of 200.0k). Ctrl+D detaches ...` between the last turn and the prompt, where one process shows the prompt alone"]
);

/// [`attach_after_turns`] with a ring that keeps a few frames: the first
/// turn fell out of it, as a long conversation's older turns do.
fn attach_after_a_long_conversation(ui: Ui) {
    attach_after_turns(ui, "6");
}
in_both_uis!(
    attach_after_a_long_conversation,
    line #[ignore = "G17 (8) / T29: the turn drawn from History has no `✻ Worked for` footer (since T24 no turn is missing); and attach says it attached last, as in attach_after_two_turns"],
    tui #[ignore = "G17 (8) / T29: the turn drawn from History has no `✻ Worked for` footer (since T24 no turn is missing); and attach says it attached last, as in attach_after_two_turns"]
);
