//! A question asked in the pane for a line (`/theme`'s picker, an ANVIL
//! block): what its asker settles with the answer reaches the pane before
//! the question's end, when the pane draws its prompt again.

use super::*;

/// Ctrl+D at the question: what the asker settles (`/theme` draws in the
/// theme it opened in again) comes before the question is over, so the
/// prompt the pane draws then is never in the theme left behind.
#[tokio::test]
async fn an_answer_is_settled_before_the_pane_hears_the_question_is_over() {
    let hub = Hub::new("s");
    let renderer = Renderer::new(std::io::stdout(), std::io::stderr(), false, false);
    let ui = Arc::new(TermUi::with_hub(renderer.inert_answer(), hub));
    let (tx, mut handoffs) = mpsc::unbounded_channel();
    ui.term
        .lock()
        .unwrap()
        .set_pane(Some(PaneHandle::new(tx.clone())));
    let _shown = term::show(&ui);
    // What is settled, told the pane where it happens.
    let settle = move |_: Option<&str>| {
        let _ = tx.send(Handoff::Line(render::Tone::Dim, "settled".into()));
    };
    let asking = ui.clone();
    let line =
        tokio::spawn(async move { asking.line("Theme 1-3 or a name: ", false, settle).await });
    let mut said = Vec::new();
    loop {
        let handoff = tokio::time::timeout(Duration::from_secs(5), handoffs.recv())
            .await
            .expect("the pane waited 5 s")
            .expect("the renderer let go of the pane");
        match handoff {
            // Ctrl+D in the pane.
            Handoff::Reply(to) => {
                let _ = to.send(None);
            }
            Handoff::Line(_, text) => said.push(text),
            Handoff::AskOver => break,
            _ => {}
        }
    }
    assert_eq!(said, ["settled"]);
    assert_eq!(line.await.unwrap(), None);
}
