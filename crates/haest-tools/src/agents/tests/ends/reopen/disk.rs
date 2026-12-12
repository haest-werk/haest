//! An ended member's history on disk (T144 F7): resumed after a restart with
//! what it had, and not lost when newer members push it out of memory.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    Message,
    fs::{Fs, MemFs},
};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, now, say},
    },
    MSG, NAME, answers, answers_after, reopenable, told,
};
use crate::agents::{
    AgentDirectory, AgentError, AgentRef, MAIN_AGENT, Sidechains, SpawnInput, members::KEPT_MAX,
};

const DIR: &str = "/s/1.d/agents";

/// What the member's first brief says: only its history can tell a resumed
/// turn about it.
const BRIEF: &str = "remember the walrus";

fn host(fs: &Arc<MemFs>) -> Host {
    Host {
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        ..Host::default()
    }
}

/// A member that answers, and notes for each request whether its history
/// holds its brief and main's message.
fn notes(seen: &Arc<Mutex<Vec<(bool, bool)>>>) -> Script {
    let seen = seen.clone();
    now(move |req, _| {
        (seen.lock().unwrap()).push((told(req, BRIEF), told(req, MSG)));
        say("done")
    })
}

/// A conversation over `fs`, its member the one `notes` watches.
fn rig(fs: &Arc<MemFs>, seen: &Arc<Mutex<Vec<(bool, bool)>>>, resumes: u32) -> Rig {
    let caps = crate::agents::SubagentCaps {
        max_concurrent: 4,
        ..reopenable(resumes)
    };
    Rig::with_host(now(|_, _| say("ok")), notes(seen), caps, host(fs))
}

/// Start member `name` in the foreground; it answers at once.
async fn start(r: &Rig, name: &str) {
    let input = SpawnInput {
        name: Some(name.into()),
        ..SpawnInput::new(BRIEF).with_description(name)
    };
    let out = (r.hub)
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await;
    assert!(out.is_ok(), "{out:?}");
}

/// Resume `name` and wait for its answer to reach main.
async fn resume(r: &Rig, name: &str) {
    let said = r.deliver(agent(MAIN_AGENT), name, MSG);
    assert!(said.is_ok(), "{said:?}");
    assert!(r.hub.settled(Duration::from_secs(60)).await);
}

/// A member that ended before a restart is resumed by one message after it,
/// on the history it had, with its caps and kind as they were.
#[tokio::test(start_paused = true)]
async fn an_ended_member_is_resumed_after_a_restart_on_its_history() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    drop(first);

    let seen = Arc::default();
    let again = rig(&fs, &seen, 2);
    assert_eq!(again.hub.restore_ended().await, 1);
    resume(&again, NAME).await;
    let seen: Vec<_> = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [(true, true)],
        "its history lost its brief or main's message"
    );
}

/// The resumes a member had used before a restart still count after it: two
/// are allowed, one was used before and one after, so a third is refused.
#[tokio::test(start_paused = true)]
async fn a_restored_member_keeps_the_count_of_its_resumes() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    resume(&first, NAME).await;
    drop(first);

    let again = rig(&fs, &Arc::default(), 2);
    assert_eq!(again.hub.restore_ended().await, 1);
    resume(&again, NAME).await;
    let third = again.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(third, Err(AgentError::ResumesUsedUp { .. })),
        "{third:?}"
    );
}

/// A host with no place for sidechains keeps an ended member in this
/// process only, as before.
#[tokio::test(start_paused = true)]
async fn without_sidechains_a_restart_keeps_no_ended_member() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    drop(first);
    let caps = reopenable(2);
    let none = Rig::new(now(|_, _| say("ok")), answers(), caps);
    assert_eq!(none.hub.restore_ended().await, 0);
    let said = none.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(said, Err(AgentError::UnknownAgent { .. })),
        "{said:?}"
    );
}

/// With `subagent_resumes` at 0 (bare haest) nothing is written, and a
/// restart restores nothing.
#[tokio::test(start_paused = true)]
async fn with_resumes_off_nothing_is_written_and_nothing_restored() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 0);
    start(&first, NAME).await;
    assert!(
        fs.read_dir(Path::new(DIR)).await.is_err(),
        "a file was written"
    );
    let again = rig(&fs, &Arc::default(), 0);
    assert_eq!(again.hub.restore_ended().await, 0);
}

/// More members ended than memory keeps: the oldest is on disk, so a
/// message to it still resumes it, on its history.
#[tokio::test(start_paused = true)]
async fn a_member_pushed_out_of_memory_is_read_back_from_disk() {
    let fs = Arc::new(MemFs::new());
    let seen = Arc::default();
    let r = rig(&fs, &seen, 2);
    let names: Vec<String> = (0..=KEPT_MAX).map(|i| format!("m{i}")).collect();
    for name in &names {
        start(&r, name).await;
    }
    seen.lock().unwrap().clear();
    resume(&r, &names[0]).await;
    let seen: Vec<_> = seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [(true, true)],
        "the oldest was resumed without its history"
    );
}

/// A history file that cannot be read back does not resume the member: main
/// reads why, and the member stays resumable.
#[tokio::test(start_paused = true)]
async fn a_history_that_cannot_be_read_is_told_and_the_member_stays_kept() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    drop(first);
    let seen = Arc::default();
    let again = rig(&fs, &seen, 2);
    assert_eq!(again.hub.restore_ended().await, 1);
    let history = Path::new(DIR).join(format!("{NAME}.json"));
    fs.write(&history, b"not json").await.unwrap();
    let said = again.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    assert!(again.hub.settled(Duration::from_secs(60)).await);
    let all = answers_after(&again, 1).await;
    assert!(all[0].contains("could not be resumed"), "{all:?}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "it ran without its history"
    );
    // Mended, it resumes: still kept.
    let mended = serde_json::to_vec(&[Message::user(BRIEF)]).unwrap();
    fs.write(&history, &mended).await.unwrap();
    assert!(again.deliver(agent(MAIN_AGENT), NAME, MSG).is_ok());
}
