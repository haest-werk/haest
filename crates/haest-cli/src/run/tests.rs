use std::{sync::Arc, time::Instant};

use haest::{
    core::fs::MemFs,
    runtime::{BuildOptions, RuntimeInputs, World, build},
    session::{Hub, SessionPrompter},
    settings::Settings,
};

use super::*;
use crate::term::TermUi;

/// Main's first model call starts a Code program in the background that
/// never ends; its next one answers.
#[derive(Clone, Default)]
struct Behind(Arc<std::sync::atomic::AtomicUsize>);

impl haest::core::Provider for Behind {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, _: haest::core::ProviderRequest) -> haest::core::ProviderStream {
        use haest::core::{AssistantMessage, AssistantPart, ToolCall};
        use std::sync::atomic::Ordering;
        let first = self.0.fetch_add(1, Ordering::SeqCst) == 0;
        haest::core::answer_stream(move |_| async move {
            let mut m = AssistantMessage::start("scripted", "m");
            if first {
                let input =
                    serde_json::json!({"code": "while (true) {}", "run_in_background": true});
                m.content.push(AssistantPart::ToolCall(ToolCall {
                    id: "call-1".into(),
                    name: "Code".into(),
                    input: input.as_object().cloned().unwrap_or_default(),
                }));
                m.stop_reason = StopReason::ToolUse;
            } else {
                let text = "carry on".into();
                m.content.push(AssistantPart::Text { text });
            }
            m
        })
    }
}

/// Ctrl+C between turns in print mode stops what the wait waits for:
/// a Code program in the background too.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_between_turns_stops_the_code_programs_in_the_background() {
    use haest::{core::LoopEvent, core::ResolvedModel, settings::BuiltinTools};

    let settings = Settings {
        code: true,
        code_background: true,
        approvals: false,
        tools: BuiltinTools::NONE,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    };
    let model = Behind::default();
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_models(move |_: &str| Ok(ResolvedModel::new(model.clone(), "m")));
    let asks = SessionPrompter::new(Hub::new("t"));
    let ui = Arc::new(TermUi::new(false));
    let mut rt = build(inputs, ui, asks, BuildOptions::default())
        .await
        .unwrap();
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let programs = rt.background_code().unwrap().clone();
    assert_eq!(programs.running(), ["c1"]);

    Brakes::of(&rt, false).stop_background();
    let stopped = tokio::time::timeout(Duration::from_secs(5), programs.stopped()).await;
    assert!(stopped.is_ok(), "the program stopped");
    rt.shut_down().await;
}

/// Ctrl+C on a command that heeds its token (`/compact`): the token fires
/// and the command ends within the grace, so what it books on the way
/// out (the summary call it stopped) is booked. Stopped, so None.
#[tokio::test]
async fn a_stopped_command_winds_down_before_it_is_dropped() {
    let cancel = CancellationToken::new();
    let booked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (heeds, book) = (cancel.clone(), booked.clone());
    let command = async move {
        heeds.cancelled().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        book.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let out = stop_on(async { Ok(()) }, &cancel, Duration::from_secs(5), command).await;
    assert!(out.is_none(), "stopped");
    assert!(cancel.is_cancelled(), "the command was told to stop");
    assert!(
        booked.load(std::sync::atomic::Ordering::SeqCst),
        "it booked what it spent before it was dropped"
    );
}

/// A command that ignores its token (a mod's that never answers) is
/// dropped once the grace is up: Ctrl+C still gets the human out.
#[tokio::test]
async fn a_stopped_command_that_ignores_the_stop_is_dropped_after_the_grace() {
    let started = Instant::now();
    let out = stop_on(
        async { Ok(()) },
        &CancellationToken::new(),
        Duration::from_millis(50),
        std::future::pending::<()>(),
    )
    .await;
    assert!(out.is_none());
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// A command that ends before any Ctrl+C is its own answer.
#[tokio::test]
async fn a_command_that_ends_first_answers() {
    let out = stop_on(
        std::future::pending(),
        &CancellationToken::new(),
        Duration::ZERO,
        async { 7 },
    )
    .await;
    assert_eq!(out, Some(7));
}

#[test]
fn only_a_clean_answer_exits_zero() {
    let code = |r, e: Option<&str>| {
        let mut end = TurnOutcome::new(r);
        end.error = e.map(String::from);
        exit_code(&end)
    };
    assert_eq!(code(StopReason::EndTurn, None), ExitCode::SUCCESS);
    assert_eq!(code(StopReason::EndTurn, Some("cap")), ExitCode::FAILURE);
    assert_eq!(code(StopReason::Error, None), ExitCode::FAILURE);
    assert_eq!(code(StopReason::Aborted, None), ExitCode::from(130));
    assert_eq!(code(StopReason::Waiting, None), ExitCode::from(75));
}
