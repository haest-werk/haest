//! A subagent's loop never touches main's history file: its calls neither
//! write it nor take an edit of it, its prompt never names it, and it reads
//! no note of haest's.

use haest_core::{
    LoopEvent, Message,
    testing::{text_answer, tool_answer},
};
use serde_json::json;

use super::{haest_notes, held, on_disk_with};
use crate::{BuildOptions, RuntimeInputs};

#[tokio::test]
async fn a_subagent_never_touches_the_history_file() {
    let dir = tempfile::tempdir().unwrap();
    let agents_too = |mut inputs: RuntimeInputs| {
        inputs.settings.agents = true;
        inputs
    };
    let (mut rt, model, file) = on_disk_with(dir.path(), agents_too, BuildOptions::default()).await;
    // Main's first call spawns a subagent, whose shell copies the file
    // before each of its next two calls; then the subagent answers, then main.
    let spawn = json!({"description": "scout", "prompt": "find it", "run_in_background": false});
    model.push(tool_answer(&[("call-1", "Agent", spawn)]));
    let snaps = [dir.path().join("snap-1"), dir.path().join("snap-2")];
    for (n, snap) in snaps.iter().enumerate() {
        let copy = format!("cp '{}' '{}'", file.display(), snap.display());
        model.push(tool_answer(&[(
            &format!("sub-{n}"),
            "Bash",
            json!({ "command": copy }),
        )]));
    }
    model.push(text_answer("found it"));
    model.push(text_answer("done"));

    let outcome = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let asked = model.requests();
    assert_eq!(asked.len(), 5, "main, the subagent's three, main");

    // What main wrote before its first call, untouched by the subagent's.
    for snap in &snaps {
        assert_eq!(
            held(snap),
            [Message::user("the task")],
            "{}",
            snap.display()
        );
    }
    let named = file.display().to_string();
    assert!(asked[0].system.contains(&named), "main's prompt names it");
    for sub in &asked[1..4] {
        assert!(!sub.system.contains(&named), "{}", sub.system);
        assert_eq!(haest_notes(&sub.messages), Vec::<&str>::new());
    }
    // Main's next call sees the step's note.
    assert!(!haest_notes(&asked[4].messages).is_empty());
}
