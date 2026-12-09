use std::sync::Arc;

use haest::{
    core::fs::MemFs,
    runtime::{BuildOptions, RuntimeInputs, World, build},
    session::{Hub, SessionPrompter, start},
    settings::Settings,
};

use super::handle::handle_on;
use crate::{prompt::Prompt, term::TermUi};

/// Round 3 UI N2, round 4 UI N1/N2: Ctrl+C catches a line on its way to
/// the conversation, before it was sent. Text, and a word the conversation
/// does not know as a command (it passes it on as text), come back to the
/// prompt, through `handle` itself; a command that began (`/help`) is said
/// stopped instead. An unknown `/word` was dropped as a command, read off
/// its slash.
#[tokio::test]
async fn a_line_stopped_on_its_way_comes_back_unless_a_command_began() {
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
    let prompt = Prompt::open(&ui.term, None, false, None).unwrap();
    for (line, back) in [
        ("fix the build", true),
        ("/no-such-command now", true),
        ("/help", false),
    ] {
        let mut given = 0;
        let stops = ui.stops_asked();
        let at_once = async { Ok(()) };
        let line_given = (line, stops, &mut given);
        let go_on = handle_on(&session, &ui, &prompt, line_given, at_once).await;
        assert!(go_on.unwrap(), "{line}");
        assert_eq!(given, u64::from(back), "{line}: given back");
    }
    session.close().await;
}
