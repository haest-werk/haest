//! An approval asked in the pane: answered there, or by a peer first.

use haest::{
    mods::{ApprovalAnswer, ApprovalRequest, Prompter},
    session::{SessionPrompter, Subscription},
    wire::{Answer, Answerer},
};

use super::*;
use crate::mods::{CliPrompter, TermPrompter};

/// A conversation's terminal in the pane, asking both the human and the
/// peers (`CliPrompter::Shared`, D44), its stream shown as `show` shows it.
pub(super) struct Asked {
    pub(super) hub: Hub,
    prompter: Arc<CliPrompter>,
    pub(super) app: App<TestBackend>,
    pub(super) handoffs: UnboundedReceiver<Handoff>,
    peer: Subscription,
    _shown: JoinHandle<()>,
}

impl Asked {
    pub(super) fn new() -> Self {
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
    pub(super) fn ask(&self) -> JoinHandle<ApprovalAnswer> {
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
