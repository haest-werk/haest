//! The terminal's UI publishes what any session's does: a host that drives
//! `haest --stdio` or the daemon (both run on [`TermUi`]) sees the same
//! frames as one on a bare [`HubUi`](haest::runtime::HubUi).

use std::{sync::Arc, time::Duration};

use haest::{
    config::{Loader, Markdown},
    core::{fs::MemFs, remedy::Limit, task_board::NewTask},
    runtime::{BuildOptions, RuntimeInputs, Ui, World, build},
    session::{Body, Hub, SessionPrompter},
    settings::Settings,
    wire::Outbound,
};

use super::TermUi;
use crate::render::{Renderer, TerminalOptions};

#[tokio::test]
async fn the_task_list_reaches_the_stream_the_terminal_publishes_into() {
    let hub = Hub::new("t");
    let mut sub = hub.subscribe(0);
    let settings = Settings {
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(|k: &str| (k == "OPENROUTER_API_KEY").then(|| "k".to_string()));
    let term = Renderer::terminal(TerminalOptions {
        markdown: Markdown::Off,
        ..TerminalOptions::default()
    });
    let ui = Arc::new(TermUi::with_hub(term, hub.clone()));
    let asks = SessionPrompter::new(hub.clone());
    let rt = build(inputs, ui, asks, BuildOptions::default())
        .await
        .unwrap();

    let task = NewTask {
        subject: "Read the code".into(),
        description: None,
        active_form: None,
    };
    rt.board().create(task).unwrap();

    let read = async {
        while let Some(frame) = sub.recv().await {
            if let Body::Wire(Outbound::Tasks { tasks }) = &frame.body {
                return tasks.iter().map(|t| t.subject.clone()).collect::<Vec<_>>();
            }
        }
        Vec::new()
    };
    let seen = tokio::time::timeout(Duration::from_secs(5), read).await;
    assert_eq!(seen.expect("no task list came"), ["Read the code"]);
}

/// A remedy is told where its setting got its value: `thinking_display`
/// from a profile is changed under that profile's table.
#[tokio::test]
async fn a_remedy_knows_the_profile_that_set_its_setting() {
    let file = "/h/.config/haest/config.toml";
    let text = "profile = \"review\"\n[profiles.review]\nthinking_display = \"summarized\"";
    let fs = MemFs::from_files([(file, text.as_bytes())]);
    let loader = Loader::new(Settings::bare("/w", "/h"))
        .user_file()
        .profile();
    let loaded = loader.load(&fs).await.unwrap();
    let ui = TermUi::new(false).with_sources(loaded.resolved);
    let text = ui.remedy(Limit::ThinkingSummary).unwrap();
    assert!(text.contains("[profiles.review]"), "{text}");
    let bare = TermUi::new(false).remedy(Limit::ThinkingSummary).unwrap();
    assert!(!bare.contains("[profiles."), "{bare}");
}
