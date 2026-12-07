//! The keys that stop something: Ctrl+C a running turn, Ctrl+D the
//! conversation at the prompt.

use crate::{
    in_both_uis, same_screens,
    support::{
        Reply, bash,
        two_ways::{Setup, Ui},
    },
};

/// Ctrl+C while a tool runs stops the turn: what is said, the call drawn
/// as stopped, and the prompt back.
fn ctrl_c_stops_a_running_turn(ui: Ui) {
    let setup = Setup {
        script: vec![bash("sleep 29"), Reply::Text("never".into())],
        args: vec!["--tools", "bash", "--approvals=false"],
        ..Setup::default()
    };
    same_screens("ctrl-c", ui, &setup, |run| {
        run.keys("wait a while\r");
        run.runs_tool("sleep 29");
        // One process has closed its prompt: the terminal makes it SIGINT.
        run.keys_now("\x03");
        run.idle_after(1);
    });
}
in_both_uis!(
    ctrl_c_stops_a_running_turn,
    line #[ignore = "NEW: Ctrl+C mid-turn: attach says `Stopping the turn... (Ctrl+C again to detach)` (one process: `... (Ctrl+C again to quit)`; a second Ctrl+C detaches where one process quits) and leaves an empty `❯` row above it"],
    tui #[ignore = "NEW: Ctrl+C mid-turn: attach says `Stopping the turn... (Ctrl+C again to detach)` (one process: `... (Ctrl+C again to quit)`; a second Ctrl+C detaches where one process quits)"]
);

/// Ctrl+D at the prompt after a turn: haest leaves the terminal, and says
/// how to come back to the conversation.
fn ctrl_d_at_the_prompt(ui: Ui) {
    let setup = Setup {
        script: vec![Reply::Text("Bye then.".into())],
        ..Setup::default()
    };
    same_screens("ctrl-d", ui, &setup, |run| {
        run.keys("one turn\r");
        run.idle_after(1);
        run.keys("\x04");
        run.exited();
    });
}
in_both_uis!(
    ctrl_d_at_the_prompt,
    line #[ignore = "G17 (7): Ctrl+D detaches instead of quitting"],
    tui #[ignore = "G17 (7): Ctrl+D detaches instead of quitting"]
);
