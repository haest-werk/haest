//! An ended member's history on disk (T144 F7): resumed after a restart with
//! what it had, and not lost when newer members push it out of memory.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use haest_core::{
    Message,
    catalog::ModelPricing,
    fs::{Fs, MemFs},
};
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, now, say},
    },
    MSG, NAME, answers, answers_after, reopenable, told,
    wake::Priced,
};
use crate::agents::{
    AgentDirectory, AgentError, AgentMessage, AgentRef, MAIN_AGENT, Sidechains, SpawnInput,
    members::KEPT_MAX,
};

pub(super) const DIR: &str = "/s/1.d/agents";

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

/// Main's message to `name`, saying it wakes the member up: one restored
/// from disk has no known idle time and counts as cold (T148).
pub(super) fn woken(name: &str) -> AgentMessage {
    AgentMessage::new(agent(MAIN_AGENT), name, MSG).with_wake_up(true)
}

/// Resume `name` and wait for its answer to reach main.
pub(super) async fn resume(r: &Rig, name: &str) {
    let said = r.hub.deliver(woken(name));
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
    let history = Path::new(DIR).join(format!("{NAME}.0.json"));
    fs.write(&history, b"not json").await.unwrap();
    let said = again.hub.deliver(woken(NAME));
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
    assert!(again.hub.deliver(woken(NAME)).is_ok());
}

/// A member restored from disk is looked up as a live one is: on a model
/// whose price has no cache discount it needs no flag, on one with a
/// discount it is cold and does (T148 review M2).
#[tokio::test(start_paused = true)]
async fn a_restored_member_needs_the_flag_only_where_the_model_has_a_cache() {
    for (price, asked) in [
        (ModelPricing::new(3.0, 3.0, 15.0), false),
        (ModelPricing::new(3.0, 0.3, 15.0), true),
    ] {
        let fs = Arc::new(MemFs::new());
        let first = rig(&fs, &Arc::default(), 2);
        start(&first, NAME).await;
        drop(first);
        let mut again = rig(&fs, &Arc::default(), 2);
        again.adjust(move |deps| deps.with_facts(Priced(price.clone())));
        assert_eq!(again.hub.restore_ended().await, 1);
        let said = again.deliver(agent(MAIN_AGENT), NAME, MSG);
        let refused = matches!(said, Err(AgentError::NeedsWakeUp { idle: None, .. }));
        assert_eq!(refused, asked, "{said:?}");
    }
}

/// A member that used every resume, after a restart, says so (not "no such
/// agent"): its meta is kept with its count, its history is not.
#[tokio::test(start_paused = true)]
async fn a_used_up_member_after_a_restart_says_used_up() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 1);
    start(&first, NAME).await;
    resume(&first, NAME).await;
    drop(first);
    let files = names_in(&fs).await;
    assert_eq!(files, [format!("{NAME}.meta.json")], "no history is kept");

    let again = rig(&fs, &Arc::default(), 1);
    again.hub.restore_ended().await;
    let said = again.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(said, Err(AgentError::ResumesUsedUp { .. })),
        "{said:?}"
    );
}

/// The file names in the sidechain directory, sorted.
async fn names_in(fs: &Arc<MemFs>) -> Vec<String> {
    let entries = fs.read_dir(Path::new(DIR)).await.unwrap_or_default();
    let mut names: Vec<String> = entries.into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

/// Each turn writes its own generation of the history and leaves only that
/// one; the meta names its fields in camelCase, the format D95 fixes.
#[tokio::test(start_paused = true)]
async fn each_turn_leaves_one_generation_and_a_camel_case_meta() {
    let fs = Arc::new(MemFs::new());
    let r = rig(&fs, &Arc::default(), 3);
    start(&r, NAME).await;
    assert_eq!(
        names_in(&fs).await,
        [format!("{NAME}.0.json"), format!("{NAME}.meta.json")]
    );
    resume(&r, NAME).await;
    assert_eq!(
        names_in(&fs).await,
        [format!("{NAME}.1.json"), format!("{NAME}.meta.json")]
    );
    let meta = fs
        .read_to_string(&Path::new(DIR).join(format!("{NAME}.meta.json")))
        .await
        .unwrap();
    for key in [
        "\"modelSpec\"",
        "\"lastTurn\"",
        "\"subagentType\"",
        "\"reopened\":1",
    ] {
        assert!(meta.contains(key), "{key} missing from {meta}");
    }
}

/// A crash after a turn's history was written and before its meta leaves the
/// last turn's history and the count its meta names: the new file is never
/// read (it could be one resume past the cap), and the next write drops it.
#[tokio::test(start_paused = true)]
async fn a_crash_before_the_meta_resumes_from_the_last_committed_turn() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    resume(&first, NAME).await;
    drop(first);
    // The second resume's turn wrote its history, then the process died.
    let orphan = Path::new(DIR).join(format!("{NAME}.2.json"));
    fs.write(&orphan, b"not even json").await.unwrap();

    let seen = Arc::default();
    let again = rig(&fs, &seen, 2);
    assert_eq!(again.hub.restore_ended().await, 1);
    resume(&again, NAME).await;
    let seen: Vec<_> = seen.lock().unwrap().clone();
    assert_eq!(seen, [(true, true)], "it did not resume from turn 1");
    // That was its last resume; the orphan went with the write.
    assert_eq!(names_in(&fs).await, [format!("{NAME}.meta.json")]);
}

/// The diagnostic log's lines.
#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl haest_core::tool::ToolServices for Log {
    fn debug(&self, message: &str) {
        self.0.lock().unwrap().push(message.to_string());
    }
}

/// A meta that does not parse, or a directory that cannot be listed, is
/// skipped, and said in the log (not swallowed).
#[tokio::test(start_paused = true)]
async fn what_cannot_be_read_back_is_logged_not_swallowed() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, &Arc::default(), 2);
    start(&first, NAME).await;
    drop(first);
    let bad = Path::new(DIR).join("broken.meta.json");
    fs.write(&bad, b"{").await.unwrap();

    let log = Arc::new(Log::default());
    let mut again = rig(&fs, &Arc::default(), 2);
    let lines = log.clone();
    again.adjust(move |d| d.with_services(lines.clone()));
    assert_eq!(again.hub.restore_ended().await, 1);
    let said = log.0.lock().unwrap().join("\n");
    assert!(said.contains("broken.meta.json"), "{said:?}");

    // A directory that is a file cannot be listed: said too.
    let file_fs = Arc::new(MemFs::new());
    file_fs.create_dir_all(Path::new("/s/1.d")).await.unwrap();
    file_fs.write(Path::new(DIR), b"x").await.unwrap();
    let log = Arc::new(Log::default());
    let mut third = rig(&file_fs, &Arc::default(), 2);
    let lines = log.clone();
    third.adjust(move |d| d.with_services(lines.clone()));
    assert_eq!(third.hub.restore_ended().await, 0);
    assert!(
        log.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("could not be listed")),
        "{:?}",
        log.0.lock().unwrap()
    );
}

/// `restore_ended` is called from a host's async code on any runtime thread:
/// its future must be `Send` (compile-only).
#[tokio::test]
async fn restore_ended_is_send() {
    fn is_send<T: Send>(_: &T) {}
    let r = rig(&Arc::new(MemFs::new()), &Arc::default(), 1);
    let future = r.hub.restore_ended();
    is_send(&future);
}
