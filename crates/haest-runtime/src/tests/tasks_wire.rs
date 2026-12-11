//! The task list on the stream: every change as the whole list, the list a
//! resumed session had at its start, an empty one after a clear. A host
//! shows the list from these frames alone.

use std::{sync::Arc, time::Duration};

use haest_core::{
    fs::MemFs,
    task_board::{NewTask, PatchStatus, TaskPatch, TaskStatus},
};
use haest_session::{Body, Hub, Subscription};
use haest_wire::{Outbound, TaskState};

use super::{Gateway, hardcoded, openrouter_key};
use crate::{BuildOptions, HubUi, Resume, Runtime, RuntimeInputs, World, build, testkit::Deny};

async fn on_hub(fs: &Arc<MemFs>, hub: &Hub, resume: Resume) -> Runtime<HubUi> {
    let inputs = RuntimeInputs::new(hardcoded(), World::files(fs.clone()))
        .with_keys(openrouter_key())
        .with_http(Gateway::default());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, HubUi::new(hub.clone()), Deny, opts)
        .await
        .unwrap()
}

/// The next task list on the stream: each task's id, subject and state.
async fn next_list(sub: &mut Subscription) -> Vec<(String, String, TaskState)> {
    let read = async {
        while let Some(frame) = sub.recv().await {
            if let Body::Wire(Outbound::Tasks { tasks }) = &frame.body {
                let seen = tasks
                    .iter()
                    .map(|t| (t.id.clone(), t.subject.clone(), t.status.clone()));
                return seen.collect();
            }
        }
        panic!("the stream ended with no task list");
    };
    let waited = tokio::time::timeout(Duration::from_secs(5), read).await;
    waited.expect("no task list came")
}

fn task(subject: &str) -> NewTask {
    NewTask {
        subject: subject.into(),
        description: None,
        active_form: None,
        metadata: None,
    }
}

#[tokio::test]
async fn every_change_to_the_task_list_is_the_whole_list_on_the_stream() {
    let (fs, hub) = (Arc::new(MemFs::new()), Hub::new("s1"));
    let mut sub = hub.subscribe(0);
    let mut rt = on_hub(&fs, &hub, Resume::New).await;
    let board = rt.board().clone();

    board.create(task("Read the code")).unwrap();
    let one = ("1".to_string(), "Read the code".to_string());
    assert_eq!(
        next_list(&mut sub).await,
        [(one.0.clone(), one.1.clone(), TaskState::Pending)]
    );
    board.create(task("Run the tests")).unwrap();
    let _ = next_list(&mut sub).await;
    let done = TaskPatch {
        status: Some(PatchStatus::Set(TaskStatus::Completed)),
        ..TaskPatch::default()
    };
    board.update("1", done).unwrap();
    let after = next_list(&mut sub).await;
    assert_eq!(after.len(), 2, "the whole list, never a delta: {after:?}");
    assert_eq!(after[0], (one.0, one.1, TaskState::Completed));
    rt.hooks().flush().await;

    let id = rt.session_id();
    let back_hub = Hub::new("s2");
    let mut back_sub = back_hub.subscribe(0);
    let _back = on_hub(&fs, &back_hub, Resume::Id(id)).await;
    let resumed = next_list(&mut back_sub).await;
    assert_eq!(resumed.len(), 2, "the resumed session's list: {resumed:?}");

    rt.clear().await.unwrap();
    assert_eq!(next_list(&mut sub).await, [], "cleared");
}

/// A task a newer haest gave a status this haest does not know goes out on
/// the stream with that word, so no watcher shows it as a to-do.
#[tokio::test]
async fn a_newer_haests_task_status_goes_out_as_written() {
    let (fs, hub) = (Arc::new(MemFs::new()), Hub::new("s1"));
    let mut sub = hub.subscribe(0);
    let rt = on_hub(&fs, &hub, Resume::New).await;
    let board = rt.board().clone();
    let cancelled = serde_json::json!({
        "id": "1", "subject": "Ship it", "status": "cancelled", "updatedAt": 1
    });
    board.restore(vec![serde_json::from_value(cancelled).unwrap()]);

    board.create(task("Run the tests")).unwrap();
    let listed = next_list(&mut sub).await;
    let words: Vec<String> = listed.iter().map(|(.., s)| s.to_string()).collect();
    assert_eq!(words, ["cancelled", "pending"]);
}
