//! What the session asks the human: an approval, answered `y`; an ANVIL
//! question in the answer.

use crate::{
    in_both_uis, same_screens,
    support::{
        FOOTER, Reply, bash,
        two_ways::{Setup, Ui},
    },
};

/// An approval asked (`--approvals`: deleting asks), answered with `y`,
/// the call run, the reply drawn.
fn an_approval_answered_with_y(ui: Ui) {
    let setup = Setup {
        script: vec![bash("rm -rf build"), Reply::Text("Cleaned.".into())],
        args: vec!["--tools", "bash", "--approvals"],
        dirs: vec!["build"],
        ..Setup::default()
    };
    same_screens("approve", ui, &setup, |run| {
        run.keys("clean up\r");
        run.shows("Allow Bash?");
        run.answer("y\r");
        run.idle_after(1);
        assert!(
            !run.home.0.join("w/build").exists(),
            "{:?}: the allowed command did not run:\n{}",
            run.way,
            run.shown()
        );
    });
}
in_both_uis!(
    an_approval_answered_with_y,
    line #[ignore = "G17 (4): one process asks the approval itself (`[y]es / [a]lways / [N]o: y`); attach answers it as a peer (`Answer at the prompt: y (yes), a (always) or n (no).`, then `❯ y`)"],
    tui #[ignore = "G17 (4): one process asks the approval itself, in the pane (`[y]es / [a]lways / [N]o: y`, no blank row above the command); attach answers it as a peer (`Answer at the prompt: ...`, then `❯ y`)"]
);

/// An answer that asks an ANVIL choice (`--anvil choice`), then the key
/// that picks its second option, and the turn after it.
fn an_anvil_question(ui: Ui) {
    const BLOCK: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";
    let setup = Setup {
        script: vec![
            Reply::Text(format!("Pick one.\n\n```anvil\n{BLOCK}\n```\n")),
            Reply::Text("Staging it is.".into()),
        ],
        args: vec!["--anvil", "choice"],
        ..Setup::default()
    };
    same_screens("anvil", ui, &setup, |run| {
        run.keys("deploy\r");
        run.shows("Deploy where?");
        run.shows(FOOTER);
        run.answer("2\r");
        run.idle_after(2);
    });
}
in_both_uis!(
    an_anvil_question,
    line #[ignore = "G17 (7): ANVIL questions (attach only draws them)"],
    tui #[ignore = "G17 (7): ANVIL questions (attach only draws them)"]
);
