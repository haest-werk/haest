mod approval;
mod line;
mod tone;
mod turn_end;

use std::time::Duration;

use crossterm::event::{KeyCode, KeyModifiers};
use haest::{
    LoopEvent,
    session::{Body, Hub},
    wire::{AskKind, Envelope, Level, Outbound, Path as WirePath, Question, WIRE_V},
};
use ratatui_core::backend::TestBackend;

use super::{
    app::tests::{app, key_to_it, transcript, typed, typed_to_it},
    *,
};
use crate::{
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
    let ask = Outbound::Ask(Question::new("Which one? ", AskKind::Question));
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
        kind: AskKind::Question,
        tool: None,
    };
    renderer.answering(frame.clone(), tell, asked, false);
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
        let (ran_tx, ran) = std::sync::mpsc::channel();
        // The wait ends once another task has run: on the one worker, that
        // task runs only if the wait moved it off. (The 10 s are a way out
        // of a held-up worker, never a measure.)
        let waits = tokio::spawn(async move {
            let _ = began_tx.send(());
            blocking(move || ran.recv_timeout(Duration::from_secs(10)).is_ok())
        });
        began.await.unwrap();
        tokio::spawn(async move {
            let _ = ran_tx.send(());
        })
        .await
        .unwrap();
        assert!(waits.await.unwrap(), "the wait held up the other task");
    });
}
