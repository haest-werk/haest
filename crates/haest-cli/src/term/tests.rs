//! The terminal's UI publishes what any session's does: a host that drives
//! `haest --stdio` or the daemon (both run on [`TermUi`]) sees the same
//! frames as one on a bare [`HubUi`](haest::runtime::HubUi).

use std::{
    sync::{Arc, mpsc},
    task::{Context, Waker},
    time::Duration,
};

use haest::{
    LoopEvent, StopReason,
    config::{Loader, Markdown},
    core::{fs::MemFs, remedy::Limit, task_board::NewTask},
    runtime::{BuildOptions, RuntimeInputs, Ui, World, build},
    session::{Body, Hub, SessionPrompter},
    settings::Settings,
    wire::{Level, Outbound, Path, State},
};

use super::{TermUi, show};
use crate::render::{
    Renderer, TerminalOptions,
    tests::{answer, status_of, turn_end},
};

/// A terminal on this process's stdout and stderr, markdown off (the
/// model's text as it is), showing `hub`.
fn terminal(hub: &Hub) -> Arc<TermUi> {
    let term = Renderer::new(std::io::stdout(), std::io::stderr(), false, false).inert_answer();
    Arc::new(TermUi::with_hub(term, hub.clone()))
}

/// The REPL opens its prompt once the session is idle, and by then the
/// turn's frames are in the stream (the session's word), but the terminal
/// draws them on a task of its own ([`show`]): the prompt waits until that
/// task has drawn them. Opened before, it had the rest of the turn drawn
/// as though it were open, above it through rustyline's printer: the
/// answer's open line ending in `❯`, then the answer and the line that
/// ends the turn under it.
#[tokio::test]
async fn the_prompt_opens_once_the_turn_is_drawn() {
    let hub = Hub::new("s");
    let ui = terminal(&hub);
    // The turn as the session publishes it, all before it says it is idle.
    hub.event(LoopEvent::TextDelta {
        text: "done".into(),
    });
    hub.event(answer("done"));
    hub.event(turn_end(StopReason::EndTurn, None));
    hub.publish(Path::main(), Outbound::Status(status_of(State::Idle, "m")));
    let (printer, above) = mpsc::channel();
    // The REPL's prompt opens as it would; the terminal starts showing the
    // stream only once it waits.
    let opens = async {
        ui.shown_so_far().await;
        ui.term.lock().unwrap().prompt_opens(Some(printer));
    };
    // Not `async { show(&ui) }`: an async block yielding the task's handle
    // is denied (clippy::async_yields_async).
    let mut shown = None;
    tokio::join!(opens, async { shown = Some(show(&ui)) });
    hub.close();
    shown.unwrap().await.unwrap();
    let above: Vec<String> = above.try_iter().collect();
    assert!(above.is_empty(), "drawn above the open prompt: {above:?}");
}

/// A frame published once the stream has closed reaches no terminal
/// (`TermUi::last_notice` makes such): the prompt waits for the stream
/// shown to its end, never for that frame.
#[tokio::test]
async fn once_the_stream_has_ended_the_prompt_opens_at_once() {
    let hub = Hub::new("s");
    let ui = terminal(&hub);
    let shown = show(&ui);
    hub.close();
    shown.await.unwrap();
    hub.notice(Level::Info, "after the end");
    let opens = std::pin::pin!(ui.shown_so_far());
    let mut cx = Context::from_waker(Waker::noop());
    assert!(
        opens.poll(&mut cx).is_ready(),
        "the prompt waits for a frame no terminal gets"
    );
}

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

/// The human's /compact reaches the stream the terminal publishes into, as
/// a bare `HubUi`'s does: the status says `compacting`, then `idle`.
#[tokio::test]
async fn a_compaction_reaches_the_stream_the_terminal_publishes_into() {
    let hub = Hub::new("c");
    hub.publish(Path::main(), Outbound::Status(status_of(State::Idle, "m")));
    let ui = terminal(&hub);
    let mut sub = hub.subscribe(hub.last_seq());
    ui.compacting(true);
    ui.compacting(false);
    hub.close();
    let mut states = Vec::new();
    while let Some(frame) = sub.recv().await {
        if let Body::Wire(Outbound::Status(s)) = &frame.body {
            states.push(s.state);
        }
    }
    assert_eq!(states, [State::Compacting, State::Idle]);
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
