use std::sync::{Arc, Barrier, Mutex, OnceLock};

use super::*;

fn new(subject: &str) -> NewTask {
    NewTask {
        subject: subject.into(),
        ..Default::default()
    }
}

#[test]
fn ids_count_up_a_dependency_is_kept_on_both_ends_and_deleting_unlinks() {
    let b = TaskBoard::default();
    let a = b.create(new("schema")).unwrap();
    let c = b.create(new("api")).unwrap();
    let patch = TaskPatch {
        add_blocked_by: vec![a.id.clone()],
        ..Default::default()
    };
    b.update(&c.id, patch).unwrap();
    assert_eq!([a.id.as_str(), c.id.as_str()], ["1", "2"]);
    assert_eq!(b.get("1").unwrap().blocks, ["2"]);
    assert_eq!(b.get("2").unwrap().blocked_by, ["1"]);
    let del = TaskPatch {
        status: Some(PatchStatus::Deleted),
        ..Default::default()
    };
    assert_eq!(b.update("1", del).unwrap(), None);
    let ids: Vec<String> = b.list().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["2"]);
    assert!(b.get("2").unwrap().blocked_by.is_empty());
}

#[test]
fn an_update_only_touches_the_fields_it_names() {
    let b = TaskBoard::default();
    b.create(NewTask {
        subject: "keep me".into(),
        description: Some("details".into()),
        active_form: None,
        metadata: None,
    })
    .unwrap();
    let patch = TaskPatch {
        status: Some(PatchStatus::Set(TaskStatus::InProgress)),
        ..Default::default()
    };
    b.update("1", patch).unwrap();
    let t = b.get("1").unwrap();
    assert_eq!(t.subject, "keep me");
    assert_eq!(t.description.as_deref(), Some("details"));
    assert_eq!(t.status, TaskStatus::InProgress);
}

#[test]
fn an_unknown_id_is_refused_before_anything_changes() {
    let b = TaskBoard::default();
    b.create(new("a")).unwrap();
    let patch = TaskPatch {
        add_blocked_by: vec!["9".into()],
        ..Default::default()
    };
    assert!(b.update("1", patch).is_err());
    assert!(b.get("1").unwrap().blocked_by.is_empty());
}

#[test]
fn a_task_blocking_itself_is_refused_before_anything_changes() {
    let snapshots = Arc::new(Mutex::new(0));
    let seen = snapshots.clone();
    let b = TaskBoard::new(move |_| *seen.lock().unwrap() += 1);
    b.create(new("a")).unwrap();
    let patch = TaskPatch {
        status: Some(PatchStatus::Set(TaskStatus::Completed)),
        add_blocked_by: vec!["1".into()],
        ..Default::default()
    };
    assert!(b.update("1", patch).is_err());
    assert_eq!(b.get("1").unwrap().status, TaskStatus::Pending);
    assert_eq!(*snapshots.lock().unwrap(), 1);
}

#[test]
fn a_restored_list_continues_the_id_count() {
    let b = TaskBoard::default();
    b.restore(vec![saved("7")]);
    assert_eq!(b.create(new("y")).unwrap().id, "8");
}

#[test]
fn completing_stamps_completed_at_from_the_board_clock_every_clone_reads() {
    let host = TaskBoard::new_with_clock(|_| {}, || 42);
    let b = host.clone();
    b.create(new("a")).unwrap();
    let patch = TaskPatch {
        status: Some(PatchStatus::Set(TaskStatus::Completed)),
        ..Default::default()
    };
    let t = b.update("1", patch).unwrap().unwrap();
    assert_eq!((t.updated_at, t.completed_at), (42, Some(42)));
}

/// A saved task with this id and nothing else set.
fn saved(id: &str) -> Task {
    Task {
        id: id.into(),
        subject: "saved".into(),
        description: None,
        active_form: None,
        status: TaskStatus::Pending,
        blocked_by: vec![],
        blocks: vec![],
        owner: None,
        metadata: None,
        updated_at: 0,
        completed_at: None,
    }
}

/// A restored id near u64::MAX (a hand-edited session file) leaves room for
/// one more task at most: no id is handed out twice.
#[test]
fn ids_stay_unique_when_the_count_runs_out() {
    let b = TaskBoard::default();
    b.restore(vec![saved(&(u64::MAX - 1).to_string())]);
    let last = b.create(new("last")).unwrap();
    assert_eq!(last.id, u64::MAX.to_string());
    assert_eq!(b.create(new("one too many")), Err(TaskError::IdsExhausted));
    let ids: Vec<String> = b.list().into_iter().map(|t| t.id).collect();
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(
        unique.len(),
        ids.len(),
        "an id was handed out twice: {ids:?}"
    );
    assert_eq!(ids.len(), 2, "the refused create added nothing");

    // Restored at the very top: nothing is left to hand out.
    let full = TaskBoard::default();
    full.restore(vec![saved(&u64::MAX.to_string())]);
    assert_eq!(full.create(new("y")), Err(TaskError::IdsExhausted));
    assert_eq!(full.list().len(), 1);
}

/// Two changes at once (main and a background subagent share one board):
/// the first one's `on_change` is slow (a host writing to disk), and the
/// second change lands while it runs. `on_change` used to hear the newer
/// list first and the older one last, so the last `tasks` record of the
/// session, which replay restores, lost the second task.
#[test]
fn the_last_list_on_change_hears_is_the_board_whatever_the_threads_did() {
    let first_in_hook = Arc::new(Barrier::new(2));
    let second_done = Arc::new(Barrier::new(2));
    let last_heard = Arc::new(Mutex::new(None::<usize>));
    let (in_hook, done, heard) = (
        first_in_hook.clone(),
        second_done.clone(),
        last_heard.clone(),
    );
    let board = TaskBoard::new(move |tasks| {
        if tasks.len() == 1 {
            // The first change's hook: the second change happens meanwhile.
            in_hook.wait();
            done.wait();
        }
        *heard.lock().unwrap() = Some(tasks.len());
    });
    let main = board.clone();
    let first = std::thread::spawn(move || main.create(new("from main")).map(|_| ()));
    first_in_hook.wait();
    board.create(new("from a subagent")).unwrap();
    second_done.wait();
    first.join().expect("the first change panicked").unwrap();
    assert_eq!(board.list().len(), 2);
    assert_eq!(
        *last_heard.lock().unwrap(),
        Some(2),
        "on_change heard an older list last"
    );
}

/// `on_change` may change the board it hears from: that change is heard
/// once the call that made it returns, in order.
#[test]
fn on_change_may_change_the_board() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let itself = Arc::new(OnceLock::<TaskBoard>::new());
    let (log, me) = (heard.clone(), itself.clone());
    let board = TaskBoard::new(move |tasks| {
        log.lock().unwrap().push(tasks.len());
        if tasks.len() == 1 {
            let b = me.get().expect("set before the first change");
            b.create(new("follow-up")).unwrap();
        }
    });
    let _ = itself.set(board.clone());
    board.create(new("first")).unwrap();
    assert_eq!(*heard.lock().unwrap(), [1, 2]);
    assert_eq!(board.list().len(), 2);
}

/// A status a newer haest added (`cancelled`), read from its session file,
/// stays as written: never a to-do the model would take up, and the next
/// save, after a change to another task, writes the word back.
#[test]
fn a_newer_haests_status_is_kept_as_written() {
    let line = r#"{"id":"1","subject":"s","status":"cancelled","updatedAt":4}"#;
    let task: Task = serde_json::from_str(line).unwrap();
    assert_ne!(task.status, TaskStatus::Pending);
    assert_eq!(task.status.as_str(), "cancelled");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let log = heard.clone();
    let board = TaskBoard::new(move |tasks: &[Task]| log.lock().unwrap().push(tasks.to_vec()));
    board.restore(vec![task]);
    board.create(new("next")).unwrap();
    let saved = heard.lock().unwrap().pop().unwrap();
    let saved = serde_json::to_value(&saved[0]).unwrap();
    assert_eq!(saved["status"], "cancelled");
}

/// Every status, each this haest knows and one a newer haest added, reads
/// back as itself: from its word, and through the session file. An
/// `Unknown` holding a known word, which would read back as that word's
/// status, cannot be made (the `compile_fail` example on [`TaskStatus`]).
#[test]
fn every_status_reads_back_as_itself() {
    let line = r#"{"id":"1","subject":"s","status":"pending","updatedAt":4}"#;
    let newer = TaskStatus::from_word("cancelled");
    for status in TaskStatus::ALL.iter().cloned().chain([newer]) {
        assert_eq!(TaskStatus::from_word(status.as_str()), status, "its word");
        let mut task: Task = serde_json::from_str(line).unwrap();
        task.status = status.clone();
        let back: Task = serde_json::from_str(&serde_json::to_string(&task).unwrap()).unwrap();
        assert_eq!(back.status, status, "through the session file");
    }
}
