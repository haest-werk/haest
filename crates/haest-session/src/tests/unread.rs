//! The person's stop gives back the person's input no turn read (T57):
//! each such input's caller reads [`SessionError::Unread`], for its sender
//! to put back where it was typed, and none of it runs. Another program's
//! input and what arrived for the conversation keep their path. Each case
//! runs twice: with the stop, and without it, where the input runs.
//!
//! Here: the stop while a turn runs, its steering on its way in or queued.
//! Between the turn's own work: between.rs; input a turn left unread
//! with no stop: again.rs. Where it races what else moves: races.rs.

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{
    AgentControl, JsonMap, Message, StopReason, Tool, ToolContext, ToolError, ToolOutput, ToolRef,
    Tools, TurnOutcome,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::json;
use tokio::sync::Notify;

use super::{hub, support::*, waits_then};

mod again;
mod between;
mod races;
use crate::{Control, Input, PendingTurn, RewritePrompt, SessionError, SessionHandle, start};

/// Whether the person stops the running turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Esc {
    Pressed,
    Not,
}

const BOTH: [Esc; 2] = [Esc::Pressed, Esc::Not];

/// Whether any request to `model` carried `text` in a user message.
fn read(model: &ScriptedProvider, text: &str) -> bool {
    let carries = |m: &Message| matches!(m, Message::User(u) if u.content.contains(text));
    (model.requests().iter()).any(|r| r.messages.iter().any(carries))
}

/// A session whose first turn (the person's "wait") runs its Wait call,
/// let go by `go`.
struct Running {
    session: SessionHandle<Recorded>,
    first: PendingTurn,
    go: Arc<Notify>,
    control: AgentControl,
    model: ScriptedProvider,
    log: Arc<std::sync::Mutex<Vec<Asked>>>,
}

impl Running {
    /// `model` answers the Wait call with each of `then`; `recorded`
    /// changes the conversation before it starts (a rewriter).
    async fn start(then: &[&str], recorded: impl FnOnce(&mut Recorded)) -> Self {
        let go = Arc::new(Notify::new());
        let model = waits_then(then);
        let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let mut driven = Recorded::new(agent(&model, wait), 5);
        recorded(&mut driven);
        let asked = model.clone();
        Self::begin(driven, go, model, move || asked.requests().len() == 1).await
    }

    /// The first turn is in its model call, which `go` lets go on to the
    /// answers `then` (no tools): input steered meanwhile stays queued on
    /// the control until a step boundary after the call.
    async fn in_the_model_call(then: &[&str]) -> Self {
        let go = Arc::new(Notify::new());
        let model = answers(then);
        let stall = Stall::until(go.clone(), model.clone());
        let driven = Recorded::new(stalling_agent(&stall), 5);
        Self::begin(driven, go, model, move || stall.calls() == 1).await
    }

    async fn begin(
        driven: Recorded,
        go: Arc<Notify>,
        model: ScriptedProvider,
        asked: impl Fn() -> bool,
    ) -> Self {
        let control = driven.agent.control();
        let log = driven.log.clone();
        let session = start(driven, hub());
        let first = session.send_input(Input::human("wait")).unwrap();
        eventually(asked).await;
        Self {
            session,
            first,
            go,
            control,
            model,
            log,
        }
    }

    async fn esc(&self, esc: Esc) {
        press(&self.session, &self.go, esc).await;
    }
}

/// The person's stop, or the Wait call let go by `go`.
async fn press(session: &SessionHandle<Recorded>, go: &Notify, esc: Esc) {
    match esc {
        Esc::Pressed => within(session.control(Control::Interrupt)).await.unwrap(),
        Esc::Not => go.notify_one(),
    }
}

/// A turn's caller: given back unread with the stop, its turn's end
/// without it.
fn given_back(esc: Esc, end: &Result<TurnOutcome, SessionError>) -> bool {
    match esc {
        Esc::Pressed => matches!(end, Err(SessionError::Unread)),
        Esc::Not => matches!(end, Ok(e) if e.stop_reason == StopReason::EndTurn),
    }
}

/// The person's input steered into the running turn and not read (the
/// stop comes in the model call): the stop gives it back, the model never
/// reads it, and nothing waits for a turn after it. Without the stop it
/// lands in the same turn.
#[tokio::test]
async fn a_persons_steer_no_turn_read_is_given_back_at_the_stop() {
    for esc in BOTH {
        let r = Running::in_the_model_call(&["answered", "read the steer"]).await;
        let steered = r.session.send_input(Input::human("also this")).unwrap();
        eventually(|| r.control.queued() == 1).await;
        r.esc(esc).await;
        let _ = within(r.first).await.unwrap();
        let steered = within(steered).await;
        assert!(given_back(esc, &steered), "{esc:?}: {steered:?}");
        assert_eq!(read(&r.model, "also this"), esc == Esc::Not, "{esc:?}");
        let now = within(r.session.snapshot()).await.unwrap();
        assert_eq!(now.queued, 0, "{esc:?}: nothing waits");
        assert!(now.waiting.is_empty(), "{esc:?}: nothing listed");
        r.session.close().await;
    }
}

/// Two of the person's steers: each caller is given back its own.
#[tokio::test]
async fn two_steers_are_each_given_back() {
    for esc in BOTH {
        let r = Running::in_the_model_call(&["answered", "read both"]).await;
        let one = r.session.send_input(Input::human("one")).unwrap();
        let two = r.session.send_input(Input::human("two")).unwrap();
        eventually(|| r.control.queued() == 2).await;
        r.esc(esc).await;
        let _ = within(r.first).await.unwrap();
        for (text, end) in [("one", within(one).await), ("two", within(two).await)] {
            assert!(given_back(esc, &end), "{esc:?} {text}: {end:?}");
            assert_eq!(read(&r.model, text), esc == Esc::Not, "{esc:?} {text}");
        }
        r.session.close().await;
    }
}

/// The person's steer, another program's and an arrival the conversation
/// steered itself: the stop gives back the person's alone. The program's
/// input and the arrival run next, as a turn nobody asked for.
#[tokio::test]
async fn only_the_persons_input_is_given_back() {
    let r = Running::in_the_model_call(&["for the rest"]).await;
    let mine = r.session.send_input(Input::human("mine")).unwrap();
    let theirs = r.session.send_input(Input::agent("theirs")).unwrap();
    eventually(|| r.control.queued() == 2).await;
    r.control.steer("an arrival");
    r.esc(Esc::Pressed).await;
    assert_eq!(
        within(r.first).await.unwrap().stop_reason,
        StopReason::Aborted
    );
    assert!(matches!(within(mine).await, Err(SessionError::Unread)));
    let theirs = within(theirs).await.unwrap();
    assert_eq!(theirs.stop_reason, StopReason::EndTurn, "it ran next");
    assert!(read(&r.model, "theirs") && read(&r.model, "an arrival"));
    assert!(!read(&r.model, "mine"));
    r.session.close().await;
}

/// The person's steer landed (the model read it after the Wait call), and
/// the stop comes during the next Wait: its caller gets the turn's end,
/// nothing back.
#[tokio::test]
async fn a_steer_the_turn_read_is_not_given_back() {
    let go = Arc::new(Notify::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "Wait", json!({}))]),
        tool_answer(&[("c2", "Wait", json!({}))]),
        text_answer("never"),
    ]);
    let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
    let driven = Recorded::new(agent(&model, wait), 5);
    let control = driven.agent.control();
    let session = start(driven, hub());
    let first = session.send_input(Input::human("wait")).unwrap();
    eventually(|| model.requests().len() == 1).await;
    let steered = session.send_input(Input::human("read it")).unwrap();
    eventually(|| control.queued() == 1).await;
    go.notify_one();
    eventually(|| model.requests().len() == 2).await;
    within(session.control(Control::Interrupt)).await.unwrap();
    assert_eq!(
        within(first).await.unwrap().stop_reason,
        StopReason::Aborted
    );
    let steered = within(steered).await.unwrap();
    assert_eq!(steered.stop_reason, StopReason::Aborted, "it ended with it");
    assert!(read(&model, "read it"));
    session.close().await;
}

/// A tool that ignores the stop: it answers only once let go.
struct Sticky(Arc<Notify>);

#[async_trait]
impl Tool for Sticky {
    fn name(&self) -> &str {
        "Wait"
    }
    fn description(&self) -> String {
        "Waits until it is let go, stopped or not.".into()
    }
    fn parameters(&self) -> serde_json::Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "wait"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        self.0.notified().await;
        Ok(ToolOutput::text("waited"))
    }
}

/// What the person sends after the stop, while the stopped turn still
/// winds down, is not given back: it runs as a turn of its own.
#[tokio::test]
async fn input_sent_after_the_stop_runs() {
    let go = Arc::new(Notify::new());
    let model = waits_then(&["after answered"]);
    let sticky = Tools::from_iter([ToolRef::new(Sticky(go.clone()))]);
    let session = start(Recorded::new(agent(&model, sticky), 5), hub());
    let first = session.send_input(Input::human("wait")).unwrap();
    eventually(|| model.requests().len() == 1).await;
    within(session.control(Control::Interrupt)).await.unwrap();
    let after = session.send_input(Input::human("typed after")).unwrap();
    let _ = within(session.snapshot()).await.unwrap();
    go.notify_one();
    assert_eq!(
        within(first).await.unwrap().stop_reason,
        StopReason::Aborted
    );
    let after = within(after).await.unwrap();
    assert_eq!(after.stop_reason, StopReason::EndTurn, "{after:?}");
    assert!(read(&model, "typed after"));
    session.close().await;
}

/// A rewriter that puts `[R] ` in front of a person's text, once its gate
/// lets go of a text that starts "slow" (one per notify, oldest first).
struct SlowMarks(Arc<Notify>);

#[async_trait]
impl RewritePrompt for SlowMarks {
    async fn rewrite_prompt(&self, text: &str) -> String {
        if text.starts_with("slow") {
            self.0.notified().await;
        }
        format!("[R] {text}")
    }
}

/// The person's steer is still being rewritten when they stop: it is given
/// back at once, while the stopped turn still winds down (its tool ignores
/// the stop). Without the stop it is rewritten, steered in and read.
#[tokio::test]
async fn a_persons_steer_still_being_rewritten_is_given_back_at_once() {
    for esc in BOTH {
        let (go, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let model = waits_then(&["read it"]);
        let sticky = Tools::from_iter([ToolRef::new(Sticky(go.clone()))]);
        let mut driven = Recorded::new(agent(&model, sticky), 5);
        driven.rewriter = Some(SlowMarks(gate.clone()).into());
        let control = driven.agent.control();
        let session = start(driven, hub());
        let first = session.send_input(Input::human("wait")).unwrap();
        eventually(|| model.requests().len() == 1).await;
        let steered = session.send_input(Input::human("slow")).unwrap();
        let steered = match esc {
            Esc::Pressed => {
                within(session.control(Control::Interrupt)).await.unwrap();
                let steered = within(steered).await;
                go.notify_one();
                steered
            }
            Esc::Not => {
                gate.notify_one();
                eventually(|| control.queued() == 1).await;
                go.notify_one();
                within(steered).await
            }
        };
        let _ = within(first).await.unwrap();
        assert!(given_back(esc, &steered), "{esc:?}: {steered:?}");
        assert_eq!(read(&model, "slow"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}
