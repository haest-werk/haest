use std::{
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use haest::{
    core::fs::MemFs,
    runtime::{BuildOptions, RuntimeInputs, World, build},
    session::{Hub, SessionPrompter, start},
    settings::Settings,
};
use tokio::sync::Notify;

use super::handle::handle_on;
use crate::{run::Session, term::TermUi};

/// A conversation on a bare runtime, and its terminal UI.
async fn conversation() -> (Arc<TermUi>, Session) {
    let settings = Settings {
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(|k: &str| (k == "OPENROUTER_API_KEY").then(|| "k".to_string()));
    let ui = Arc::new(TermUi::new(false));
    let asks = SessionPrompter::new(Hub::new("t"));
    let rt = build(inputs, ui.clone(), asks, BuildOptions::default())
        .await
        .unwrap();
    let session = start(rt, Hub::new("t"));
    (ui, session)
}

/// Round 3 UI N2, round 4 UI N1/N2: Ctrl+C catches a line on its way to
/// the conversation, before it was sent. Text, and a word the conversation
/// does not know as a command (it passes it on as text), come back to the
/// prompt, through `handle` itself; a command that began (`/help`) is said
/// stopped instead. An unknown `/word` was dropped as a command, read off
/// its slash.
#[tokio::test]
async fn a_line_stopped_on_its_way_comes_back_unless_a_command_began() {
    let (ui, session) = conversation().await;
    for (line, back) in [
        ("fix the build", true),
        ("/no-such-command now", true),
        ("/help", false),
    ] {
        let mut given = 0;
        let stops = ui.stops_asked();
        let at_once = async { Ok(()) };
        let give_back = |_: &str| given += 1;
        let go_on = handle_on(&session, &ui, (line, stops), give_back, at_once).await;
        assert!(go_on.unwrap(), "{line}");
        assert_eq!(given, u64::from(back), "{line}: given back");
    }
    session.close().await;
}

/// Round 5 UI N4: a line stopped before its job started (a job ahead of
/// it held the conversation through the stop's grace) never ran, so it
/// comes back to the prompt and nothing is said stopped
/// (`Reached::Nothing`).
#[tokio::test]
async fn a_line_stopped_before_its_job_started_comes_back() {
    let (ui, session) = conversation().await;
    let (first, second) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let busy = |go: Arc<Notify>, running: Arc<AtomicBool>| {
        session.with(move |_| {
            Box::pin(async move {
                running.store(true, Ordering::SeqCst);
                go.notified().await;
            })
        })
    };
    let ran = Arc::new(AtomicBool::new(false));
    let mut ahead = pin!(busy(first.clone(), ran.clone()));
    let started = async {
        while !ran.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::select! {
        _ = &mut ahead => panic!("the job ahead runs until let go"),
        () = started => {}
    }
    let mut given = 0;
    {
        let stops = ui.stops_asked();
        let give_back = |_: &str| given += 1;
        let at_once = async { Ok(()) };
        let typed = ("fix the build", stops);
        let mut line = pin!(handle_on(&session, &ui, typed, give_back, at_once));
        // Its hold is asked, behind the job ahead; a second job is asked
        // after the hold and before the line's own job.
        let mut behind = pin!(busy(second.clone(), Arc::default()));
        tokio::select! {
            biased;
            _ = &mut line => panic!("the job ahead holds the line's hold"),
            _ = &mut behind => panic!("the job ahead holds it"),
            () = std::future::ready(()) => {}
        }
        first.notify_one();
        let go_on = tokio::time::timeout(Duration::from_secs(10), &mut line).await;
        assert!(go_on.expect("the stop's grace ends it").unwrap());
        second.notify_one();
        let _ = tokio::time::timeout(Duration::from_secs(5), behind).await;
    }
    let _ = ahead.await;
    assert_eq!(given, 1, "it never ran: given back");
    session.close().await;
}
