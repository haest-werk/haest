//! A background job on the stream: the running set as it changes, what the
//! job prints, how it ended. A host shows its jobs from these frames alone.

use std::time::Duration;

use haest_core::{ChildEnv, WorkspaceMode, tool::ToolContext};
use haest_session::{Body, Hub};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::NewJob;
use haest_wire::{JobEnd, Outbound};
use haest_workspace::RealWorkspace;

use crate::{BuildOptions, HubUi, RuntimeInputs, World, build, testkit::Deny};

#[tokio::test]
async fn a_background_job_s_life_is_on_the_stream() {
    let dir = tempfile::tempdir().unwrap();
    let settings = Settings {
        approvals: false,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.path().join("data"),
        ..Settings::bare(dir.path(), dir.path())
    };
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let hub = Hub::new("s1");
    let mut sub = hub.subscribe(0);
    let inputs = RuntimeInputs::new(settings, world).with_keys(super::openrouter_key());
    let rt = build(
        inputs,
        HubUi::new(hub.clone()),
        Deny,
        BuildOptions::default(),
    );
    let rt = rt.await.unwrap();

    let ws = RealWorkspace::new(std::env::vars().collect());
    let ctx = ToolContext::new(dir.path(), ws);
    let jobs = rt.jobs().expect("real bash runs background jobs");
    let job = jobs.start(NewJob::new("echo from-the-job"), &ctx).unwrap();

    let (mut sets, mut printed, mut ended) = (Vec::new(), String::new(), None);
    let read = async {
        while let Some(frame) = sub.recv().await {
            match &frame.body {
                Body::Wire(Outbound::Jobs { running }) => {
                    sets.push(running.iter().map(|j| j.id.clone()).collect::<Vec<_>>());
                }
                Body::Wire(Outbound::JobOutput { job: id, text }) if *id == job.id => {
                    printed.push_str(text);
                }
                Body::Wire(Outbound::JobEnded {
                    job: id, how, code, ..
                }) if *id == job.id => {
                    ended = Some((*how, *code));
                }
                _ => {}
            }
            if ended.is_some() && sets.last().is_some_and(Vec::is_empty) {
                return;
            }
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), read).await;
    waited.expect("the job's frames never all came");

    assert_eq!(sets.first(), Some(&vec![job.id.clone()]), "{sets:?}");
    assert!(printed.contains("from-the-job"), "{printed:?}");
    assert_eq!(ended, Some((JobEnd::Exited, Some(0))));
}
