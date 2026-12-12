//! T157: a member that was started without the instruction files in its
//! system prompt keeps that choice when main resumes it, and when a restart
//! brings it back from disk; what it had is its choice, not its kind's.

use std::sync::Arc;

use haest_core::fs::{Fs, MemFs};
use std::path::Path;
use tokio_util::sync::CancellationToken;

use super::{
    super::super::{
        fake::OMITTED,
        support::{Host, Rig, explore_or_general, now, say},
    },
    NAME, answers,
    disk::{DIR, resume},
    reopenable,
};
use crate::agents::{
    AgentDirectory, AgentRef, Sidechains, SpawnInput, SubagentCaps, SubagentTypes,
};

/// A conversation that keeps its ended members on `fs`, its host's kinds
/// `kinds`.
fn rig(fs: &Arc<MemFs>, kinds: Option<SubagentTypes>) -> Rig {
    let caps = SubagentCaps {
        max_concurrent: 4,
        ..reopenable(2)
    };
    let host = Host {
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        kinds,
        ..Host::default()
    };
    Rig::with_host(now(|_, _| say("ok")), answers(), caps, host)
}

/// `explore` (the default kind) omits the files; `general` does not.
fn explore_omitting() -> SubagentTypes {
    explore_or_general().with_kinds_omitting_context(["explore"])
}

/// Start the member in the foreground; it answers at once.
async fn start(r: &Rig, input: SpawnInput) {
    let input = SpawnInput {
        name: Some(NAME.into()),
        ..input.with_description(NAME)
    };
    let out = (r.hub)
        .spawn(&AgentRef::main(), input, &CancellationToken::new())
        .await;
    assert!(out.is_ok(), "{out:?}");
}

/// For each model call a subagent made, whether its prompt left the
/// instruction files out.
fn omitted(r: &Rig) -> Vec<bool> {
    let systems = r.parent.provider.sub_systems.lock().unwrap().clone();
    systems.iter().map(|s| s.contains(OMITTED)).collect()
}

/// A resumed member's prompt is the one it started with: omitted if it was,
/// kept if it was, and an explicit false in a kind that omits them stays
/// false (the member's choice is kept, not looked up again by kind).
#[tokio::test(start_paused = true)]
async fn a_resumed_member_keeps_its_choice() {
    let cases = [
        (SpawnInput::new("p").with_omit_context(true), None, true),
        (SpawnInput::new("p"), None, false),
        (SpawnInput::new("p"), Some(explore_omitting()), true),
        (
            SpawnInput::new("p").with_omit_context(false),
            Some(explore_omitting()),
            false,
        ),
    ];
    for (input, kinds, omits) in cases {
        let r = rig(&Arc::new(MemFs::new()), kinds);
        let input = match r.parent.host.kinds {
            Some(_) => input.with_subagent_type("explore"),
            None => input,
        };
        start(&r, input).await;
        resume(&r, NAME).await;
        assert_eq!(omitted(&r), [omits, omits], "started, then resumed");
    }
}

/// A restart brings the member back from disk with its choice, whatever
/// the host's kinds are now: it is written beside the kind.
#[tokio::test(start_paused = true)]
async fn a_restored_member_keeps_its_choice() {
    let cases = [
        (SpawnInput::new("p").with_omit_context(true), None, true),
        (SpawnInput::new("p"), None, false),
        // Marked by its kind, and the host of the next process has no kinds.
        (SpawnInput::new("p"), Some(explore_omitting()), true),
    ];
    for (input, kinds, omits) in cases {
        let fs = Arc::new(MemFs::new());
        let first = rig(&fs, kinds.clone());
        let input = match kinds {
            Some(_) => input.with_subagent_type("explore"),
            None => input,
        };
        start(&first, input).await;
        drop(first);

        let again = rig(&fs, None);
        assert_eq!(again.hub.restore_ended().await, 1);
        resume(&again, NAME).await;
        assert_eq!(omitted(&again), [omits], "restored, then resumed");
    }
}

/// A meta written before the field existed has no key for it: it reads as
/// kept, and a meta that has the key says so.
#[tokio::test(start_paused = true)]
async fn a_meta_without_the_key_reads_as_the_files_kept() {
    let fs = Arc::new(MemFs::new());
    let first = rig(&fs, None);
    start(&first, SpawnInput::new("p").with_omit_context(true)).await;
    drop(first);

    let meta = Path::new(DIR).join(format!("{NAME}.meta.json"));
    let mut json: serde_json::Value =
        serde_json::from_slice(&fs.read(&meta).await.unwrap()).unwrap();
    let object = json.as_object_mut().unwrap();
    assert_eq!(
        object.remove("omitContext"),
        Some(true.into()),
        "the key was written"
    );
    fs.write(&meta, json.to_string().as_bytes()).await.unwrap();

    let again = rig(&fs, None);
    assert_eq!(again.hub.restore_ended().await, 1);
    resume(&again, NAME).await;
    assert_eq!(omitted(&again), [false]);
}
