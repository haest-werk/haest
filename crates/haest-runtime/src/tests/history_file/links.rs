//! A history file the model's shell swapped for a link to another file:
//! haest runs outside the sandbox, so it must never read what the link
//! names, nor write through it.

use haest_core::{
    LoopEvent, Message,
    testing::{text_answer, tool_answer},
};
use serde_json::json;

use super::{on_disk, users};

/// The model's shell makes the history file `link` (`ln -s` or `ln`) of a
/// file outside its reach that reads as an edit.
async fn swapped_for(link: &str) {
    let dir = tempfile::tempdir().unwrap();
    let victim = dir.path().join("elsewhere.json");
    let secret = users(&["a secret"]).to_string();
    std::fs::write(&victim, &secret).unwrap();
    let (mut rt, model, file) = on_disk(dir.path()).await;
    let command = format!(
        "rm -f '{f}' && {link} '{v}' '{f}'",
        f = file.display(),
        v = victim.display()
    );
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({ "command": command }),
    )]));
    model.push(text_answer("done"));

    let outcome = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{link}: {outcome:?}");
    let sent = &model.requests()[1].messages;
    assert_eq!(
        sent[0],
        Message::user("the task"),
        "{link}: what it names is never read"
    );
    assert_eq!(
        std::fs::read_to_string(&victim).unwrap(),
        secret,
        "{link}: never written through"
    );
    let now = std::fs::symlink_metadata(&file).unwrap();
    assert!(now.file_type().is_file(), "{link}: a file of its own again");
    assert_eq!(super::held(&file), *sent, "{link}: holding what was sent");
}

#[tokio::test]
async fn a_history_file_swapped_for_a_symlink_is_neither_read_nor_written_through() {
    swapped_for("ln -s").await;
}

#[tokio::test]
async fn a_history_file_swapped_for_a_hard_link_is_neither_read_nor_written_through() {
    swapped_for("ln").await;
}
