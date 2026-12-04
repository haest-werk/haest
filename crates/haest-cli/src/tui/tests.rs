mod tone;
mod turn_end;

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers};
use haest::{
    LoopEvent,
    mods::{ApprovalAnswer, ApprovalRequest, Prompter},
    session::{Body, Hub, SessionPrompter, Subscription},
    wire::{Answer, Answerer, Envelope, Level, Outbound, Path as WirePath, WIRE_V},
};
use ratatui_core::backend::TestBackend;

use super::{
    app::tests::{app, key, transcript, typed},
    *,
};
use crate::{
    mods::{CliPrompter, TermPrompter},
    render::{self, Renderer},
    term::{self, TermUi},
};

/// Only an interactive run at a terminal that can show it draws the pane;
/// a run that always draws lines says why only when `--ui tui` asked it.
#[test]
fn the_pane_is_for_an_interactive_run_at_a_terminal() {
    assert_eq!(
        choose(UiMode::Line, true, None, Ok(())),
        Drawing::Lines(None)
    );
    assert_eq!(choose(UiMode::Tui, false, None, Ok(())), Drawing::Pane);
    let unasked = choose(UiMode::Tui, false, Some("-p"), Ok(()));
    assert_eq!(unasked, Drawing::Lines(None));
    let flagged = choose(UiMode::Tui, true, Some("--json"), Ok(()));
    assert_eq!(
        flagged,
        Drawing::Lines(Some(
            "--ui tui draws an interactive haest only: --json draws lines".into()
        ))
    );
    let no_terminal = choose(UiMode::Tui, false, None, Err("stdin is not a terminal"));
    assert_eq!(
        no_terminal,
        Drawing::Lines(Some(
            "ui = tui: stdin is not a terminal, so haest draws lines".into()
        ))
    );
}

/// A conversation's terminal in the pane, asking both the human and the
/// peers (`CliPrompter::Shared`, D44), its stream shown as `show` shows it.
struct Asked {
    hub: Hub,
    prompter: Arc<CliPrompter>,
    app: App<TestBackend>,
    handoffs: UnboundedReceiver<Handoff>,
    peer: Subscription,
    _shown: JoinHandle<()>,
}

impl Asked {
    fn new() -> Self {
        let hub = Hub::new("s");
        let peer = hub.subscribe(0);
        // Nothing reaches stdout or stderr while the pane is up.
        let renderer = Renderer::new(std::io::stdout(), std::io::stderr(), false, false);
        let ui = Arc::new(TermUi::with_hub(renderer.inert_answer(), hub.clone()));
        let (tx, handoffs) = mpsc::unbounded_channel();
        ui.term.lock().unwrap().set_pane(Some(PaneHandle::new(tx)));
        let shown = term::show(&ui, hub.subscribe(0));
        let terminal = TermPrompter::new(ui, Ok(()));
        let prompter = CliPrompter::Shared(terminal, SessionPrompter::new(hub.clone()));
        Self {
            hub,
            prompter: Arc::new(prompter),
            app: app(60, 12),
            handoffs,
            peer,
            _shown: shown,
        }
    }

    /// The approval of `rm -rf build` asked.
    fn ask(&self) -> JoinHandle<ApprovalAnswer> {
        let prompter = self.prompter.clone();
        tokio::spawn(async move {
            let req = ApprovalRequest::new("Bash", "delete the build dir")
                .with_input_preview("rm -rf build");
            prompter.prompt(&req).await
        })
    }

    /// The pane takes what the renderer sends until `done`.
    async fn until(&mut self, done: impl Fn(&App<TestBackend>) -> bool) {
        while !done(&self.app) {
            let handoff = tokio::time::timeout(Duration::from_secs(5), self.handoffs.recv())
                .await
                .expect("the pane waited 5 s for the renderer")
                .expect("the renderer let go of the pane");
            self.app.receive(handoff).unwrap();
            self.app.draw(std::time::Instant::now()).unwrap();
        }
    }

    /// The next frame of the stream that `pick` finds something in.
    async fn next<T>(&mut self, pick: impl Fn(&Outbound) -> Option<T>) -> T {
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(5), self.peer.recv())
                .await
                .expect("the stream waited 5 s")
                .expect("the stream closed");
            if let Body::Wire(wire) = &frame.body
                && let Some(found) = pick(wire)
            {
                return found;
            }
        }
    }

    async fn answered_by(&mut self) -> Answerer {
        self.next(|w| match w {
            Outbound::ApprovalAnswered { by, .. } => Some(*by),
            _ => None,
        })
        .await
    }
}

async fn within<T>(task: JoinHandle<T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("still waiting 5 s later")
        .unwrap()
}

/// An approval is asked in the pane, answered there with a word and
/// Enter: the prompter has it, peers read the terminal answered, and the
/// transcript keeps what was asked with what was typed to it.
#[tokio::test]
async fn an_approval_is_answered_in_the_pane() {
    let mut asked = Asked::new();
    let answer = asked.ask();
    asked.until(|app| app.asking.is_some()).await;
    typed(&mut asked.app, "y");
    key(&mut asked.app, KeyCode::Enter, KeyModifiers::NONE);
    // The pane goes on taking what comes: the prompter's wait, its end.
    asked.until(|app| app.asking.is_none()).await;
    assert_eq!(within(answer).await, ApprovalAnswer::Allow);
    assert_eq!(asked.answered_by().await, Answerer::Terminal);
    let said = transcript(&asked.app);
    let command = said.iter().position(|l| l.contains("rm -rf build"));
    let typed_y = said.iter().rposition(|l| l.ends_with('y'));
    assert!(command.is_some() && command < typed_y, "{said:?}");
}

/// The human's turn, once the prompt has it, goes into the transcript as
/// a block: a blank row, `❯ ` and the first line, the next under it.
#[test]
fn the_humans_turn_goes_into_the_transcript_as_a_block() {
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer =
        Renderer::new(std::io::sink(), std::io::sink(), false, false).tool_blocks(|| 60);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let inline = Inline::new(TestBackend::new(60, 14)).unwrap();
    let mut app = App::new(inline, Composer::new(None), false);
    renderer.notice(Level::Info, "before");
    assert!(renderer.echo("hello\nworld"));
    while let Ok(handoff) = handoffs.try_recv() {
        app.receive(handoff).unwrap();
    }
    app.draw(std::time::Instant::now()).unwrap();
    let said: Vec<String> = transcript(&app)
        .iter()
        .map(|l| l.trim_end().to_owned())
        .collect();
    let at = said.iter().position(|l| l == "before").unwrap();
    assert_eq!(said[at + 1..at + 4], ["", "❯ hello", "  world"], "{said:?}");
}

/// The terminal's own question after a block starts after a blank row in
/// the pane too, as in the line mode: once answered, its line goes into the
/// transcript apart from the block above it. While it is asked, the pane's
/// own row above it is the one blank row.
#[test]
fn a_question_after_a_block_starts_after_a_blank_row_in_the_pane() {
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer =
        Renderer::new(std::io::sink(), std::io::sink(), false, false).tool_blocks(|| 60);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let mut app = app(60, 30);
    let themes = crate::palette::list(std::path::Path::new("/nowhere"));
    let themes = [(crate::palette::Ground::Terminal, themes[..2].to_vec())];
    renderer.themes(&themes, "ansi", "~/themes");
    let ask = Outbound::Ask {
        text: "Which one? ".into(),
        approval: None,
    };
    let frame = Envelope {
        v: WIRE_V,
        sid: "s".into(),
        seq: 1,
        ts: 0,
        path: WirePath::main(),
        msg: None,
        body: Body::Wire(ask),
    };
    let (tell, _drawn) = oneshot::channel();
    let asked = render::Asked {
        kind: render::Kind::Question,
        tool: None,
    };
    renderer.answering(frame.clone(), tell, asked, false, render::Tone::Warning);
    renderer.frame(&frame, std::time::Instant::now());
    let mut said = |app: &mut App<TestBackend>| {
        while let Ok(handoff) = handoffs.try_recv() {
            app.receive(handoff).unwrap();
        }
        app.draw(std::time::Instant::now()).unwrap();
        let said: Vec<String> = transcript(app)
            .iter()
            .map(|l| l.trim_end().to_owned())
            .collect();
        said
    };
    let asking = said(&mut app);
    assert!(app.asking.is_some(), "{asking:?}");
    assert!(asking.last().is_some_and(|l| !l.is_empty()), "{asking:?}");
    renderer.answered(true);
    let said = said(&mut app);
    let at = said.iter().position(|l| l.starts_with("Which one?"));
    let at = at.unwrap_or_else(|| panic!("no question in {said:?}"));
    assert!(said[at - 1].is_empty(), "{said:?}");
}

/// Markdown the answer holds back (a paragraph a table could still follow)
/// goes into the transcript before the tool call that comes after it, and
/// drawn: the transcript reads in the order the turn ran.
#[test]
fn the_answer_held_back_goes_before_the_tool_call_after_it() {
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    let mut renderer = Renderer::new(std::io::sink(), std::io::sink(), false, false)
        .inert_answer()
        .markdown(|| 60, false);
    renderer.set_pane(Some(PaneHandle::new(tx)));
    let inline = Inline::new(TestBackend::new(60, 12)).unwrap();
    let mut app = App::new(inline, Composer::new(None), renderer.draws_markdown());
    let now = std::time::Instant::now();
    let text = "I will **look** first.\n".into();
    renderer.event(&LoopEvent::TextDelta { text }, now);
    let id = "c1".into();
    let name = "Bash".into();
    renderer.event(&LoopEvent::ToolCallStart { id, name }, now);
    renderer.notice(Level::Info, "the tool's own line");
    while let Ok(handoff) = handoffs.try_recv() {
        app.receive(handoff).unwrap();
    }
    app.draw(now).unwrap();
    let said = transcript(&app);
    let answer = said.iter().position(|l| l.contains("I will look first."));
    let tool = said.iter().position(|l| l.contains("the tool's own line"));
    assert!(answer.is_some() && answer < tool, "{said:?}");
}

/// A wait on the terminal (where its cursor is, which keys it tells apart:
/// up to 2 s at one that never answers) holds up none of the runtime's
/// other tasks, on a runtime of one worker too (RS-INT-5).
#[test]
fn a_wait_on_the_terminal_holds_up_no_other_task() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (began_tx, began) = oneshot::channel();
        let waits = tokio::spawn(async move {
            let _ = began_tx.send(());
            blocking(|| std::thread::sleep(Duration::from_millis(600)));
        });
        began.await.unwrap();
        let asked = std::time::Instant::now();
        tokio::spawn(async {}).await.unwrap();
        let took = asked.elapsed();
        assert!(took < Duration::from_millis(300), "held up {took:?}");
        waits.await.unwrap();
    });
}

/// A peer answers first: its answer counts, the pane's prompt is
/// withdrawn, and a key typed afterwards is the composer's, no answer.
#[tokio::test]
async fn a_peers_answer_withdraws_the_panes_prompt() {
    let mut asked = Asked::new();
    let answer = asked.ask();
    let ask = asked
        .next(|w| match w {
            Outbound::ApprovalAsk { ask, .. } => Some(*ask),
            _ => None,
        })
        .await;
    asked.until(|app| app.asking.is_some()).await;
    asked.hub.answer(ask, Answer::Deny).unwrap();
    assert_eq!(within(answer).await, ApprovalAnswer::Deny);
    assert_eq!(asked.answered_by().await, Answerer::Peer);
    asked.until(|app| app.asking.is_none()).await;
    typed(&mut asked.app, "y");
    assert_eq!(asked.app.composer.text(), "y");
}
