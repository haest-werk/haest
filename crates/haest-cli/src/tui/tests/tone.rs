//! How the terminal's own questions reach the pane and the stream: one
//! asked for a line (`/theme`'s picker, an ANVIL block) warns of nothing and
//! is plain; an approval warns, and is drawn so. Its frame says which, so a
//! watcher draws it the same.

use haest::wire::AskKind;

use super::{approval::Asked, *};

/// The tone of the next question the pane is handed.
async fn asked_in(handoffs: &mut UnboundedReceiver<Handoff>) -> render::Tone {
    loop {
        let handoff = tokio::time::timeout(Duration::from_secs(5), handoffs.recv())
            .await
            .expect("the pane waited 5 s for a question")
            .expect("the renderer let go of the pane");
        if let Handoff::Ask { tone, .. } = handoff {
            return tone;
        }
    }
}

/// What an ask frame asks, if `wire` is one.
fn ask_kind(wire: &Outbound) -> Option<AskKind> {
    match wire {
        Outbound::Ask(q) => Some(q.kind),
        _ => None,
    }
}

/// A question asked for a line (`TermUi::line`, as `/theme` and an ANVIL
/// block ask theirs) is drawn plain, and its frame says it warns of nothing.
#[tokio::test]
async fn a_question_for_a_line_is_drawn_plain() {
    let hub = Hub::new("s");
    let mut stream = hub.subscribe(0);
    let renderer = Renderer::new(std::io::stdout(), std::io::stderr(), false, false);
    let ui = Arc::new(TermUi::with_hub(renderer.inert_answer(), hub.clone()));
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    ui.term.lock().unwrap().set_pane(Some(PaneHandle::new(tx)));
    let _shown = term::show(&ui);
    let asking = ui.clone();
    let line =
        tokio::spawn(async move { asking.line("Theme 1-3 or a name: ", false, |_| {}).await });
    assert_eq!(asked_in(&mut handoffs).await, render::Tone::Plain);
    let kind = loop {
        let frame = stream.recv().await.expect("the stream closed");
        if let Body::Wire(wire) = &frame.body
            && let Some(kind) = ask_kind(wire)
        {
            break kind;
        }
    };
    assert_eq!(kind, AskKind::Question);
    line.abort();
}

/// An approval is drawn as a warning: it asks to run something. Its frame
/// says so too.
#[tokio::test]
async fn an_approval_is_drawn_as_a_warning() {
    let mut asked = Asked::new();
    let answer = asked.ask();
    assert_eq!(asked_in(&mut asked.handoffs).await, render::Tone::Warning);
    assert_eq!(asked.next(ask_kind).await, AskKind::Permission);
    answer.abort();
}
