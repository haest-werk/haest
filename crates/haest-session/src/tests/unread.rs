//! The person's stop gives back the person's input no turn read (T57):
//! each such input's caller reads [`SessionError::Unread`], for its sender
//! to put back where it was typed, and none of it runs. Another program's
//! input and what arrived for the conversation keep their path. Each case
//! runs twice: with the stop, and without it, where the input runs.

use std::{pin::pin, sync::Arc};

use async_trait::async_trait;
use futures::FutureExt as _;
use haest_core::{
    AgentControl, JsonMap, Message, StopReason, Tool, ToolContext, ToolError, ToolOutput, ToolRef,
    Tools, TurnOutcome,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::json;
use tokio::sync::Notify;

use super::{hub, support::*, waits_then};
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

/// The person's input waits for a turn of its own behind the running one:
/// the stop gives it back. Without it, it runs next.
#[tokio::test]
async fn a_persons_input_queued_behind_the_turn_is_given_back() {
    for esc in BOTH {
        let go = Arc::new(Notify::new());
        let model = waits_then(&["first done", "next done"]);
        let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let session = start(Recorded::new(agent(&model, wait), 5), hub());
        let hold = within(session.hold()).await.unwrap();
        let first = session.send_input(Input::human("wait")).unwrap();
        let next = session.send_input(Input::human("next")).unwrap();
        drop(hold);
        eventually(|| model.requests().len() == 1).await;
        press(&session, &go, esc).await;
        let _ = within(first).await.unwrap();
        let next = within(next).await;
        assert!(given_back(esc, &next), "{esc:?}: {next:?}");
        assert_eq!(read(&model, "next"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}

/// The person's input waits behind a change that waits for the turn's end
/// (a clear): the stop gives it back, and the clear is still made.
#[tokio::test]
async fn a_persons_input_behind_a_waiting_change_is_given_back() {
    for esc in BOTH {
        let r = Running::start(&["first done", "after done"], |_| {}).await;
        let mut clear = pin!(r.session.control(Control::Clear));
        assert!((&mut clear).now_or_never().is_none(), "the clear waits");
        let after = r
            .session
            .send_input(Input::human("after the clear"))
            .unwrap();
        let _ = within(r.session.snapshot()).await.unwrap();
        r.esc(esc).await;
        let _ = within(r.first).await.unwrap();
        within(clear).await.unwrap();
        let after = within(after).await;
        assert!(given_back(esc, &after), "{esc:?}: {after:?}");
        assert_eq!(read(&r.model, "after the clear"), esc == Esc::Not);
        r.session.close().await;
    }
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

/// The turn ended with two of the person's steers still being rewritten;
/// the first goes in as the turn hands them on, then the stop comes: both
/// are given back, the one on the control and the one still being
/// rewritten. Without the stop they run next, together.
#[tokio::test]
async fn a_stop_while_the_turn_hands_on_its_steers_gives_them_all_back() {
    for esc in BOTH {
        let gate = Arc::new(Notify::new());
        let rewriter = SlowMarks(gate.clone());
        let r = Running::start(&["first done", "both answered"], |d| {
            d.rewriter = Some(rewriter.into());
        })
        .await;
        let one = r.session.send_input(Input::human("slow one")).unwrap();
        let two = r.session.send_input(Input::human("slow two")).unwrap();
        let _ = within(r.session.snapshot()).await.unwrap();
        r.go.notify_one();
        assert_eq!(
            within(r.first).await.unwrap().stop_reason,
            StopReason::EndTurn
        );
        gate.notify_one();
        eventually(|| r.control.queued() == 1).await;
        match esc {
            Esc::Pressed => within(r.session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => gate.notify_one(),
        }
        for (text, end) in [("one", within(one).await), ("two", within(two).await)] {
            assert!(given_back(esc, &end), "{esc:?} {text}: {end:?}");
            assert_eq!(read(&r.model, text), esc == Esc::Not, "{esc:?} {text}");
        }
        assert_eq!(
            r.control.queued(),
            0,
            "{esc:?}: nothing left on the control"
        );
        r.session.close().await;
    }
}

/// A hold keeps the person's input waiting between turns, and the stop
/// comes then: it is given back. Without the stop it runs once the hold
/// goes.
#[tokio::test]
async fn a_persons_input_held_back_is_given_back_at_a_stop_between_turns() {
    for esc in BOTH {
        let model = answers(&["held answered"]);
        let session = start(Recorded::new(agent(&model, Tools::new()), 5), hub());
        let hold = within(session.hold()).await.unwrap();
        let held = session.send_input(Input::human("held")).unwrap();
        let now = within(session.snapshot()).await.unwrap();
        assert_eq!(now.queued, 1, "it waits");
        match esc {
            Esc::Pressed => within(session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => drop(hold),
        }
        let held = within(held).await;
        assert!(given_back(esc, &held), "{esc:?}: {held:?}");
        assert_eq!(read(&model, "held"), esc == Esc::Not, "{esc:?}");
        let now = within(session.snapshot()).await.unwrap();
        assert_eq!(now.queued, 0, "{esc:?}: nothing waits");
        session.close().await;
    }
}

/// The person's steer was still being rewritten when the turn ended, so it
/// waits to run next; a hold keeps it waiting, and the stop comes then: it
/// is given back. Without the stop it runs once the hold goes, as the
/// person's, rewritten once.
#[tokio::test]
async fn a_persons_input_left_for_the_next_turn_is_given_back_at_a_stop_between_turns() {
    for esc in BOTH {
        let gate = Arc::new(Notify::new());
        let rewriter = SlowMarks(gate.clone());
        let r = Running::start(&["first done", "slow answered"], |d| {
            d.rewriter = Some(rewriter.into());
        })
        .await;
        let steered = r.session.send_input(Input::human("slow")).unwrap();
        let mut hold = Box::pin(r.session.hold());
        assert!((&mut hold).now_or_never().is_none(), "the hold waits");
        let _ = within(r.session.snapshot()).await.unwrap();
        r.go.notify_one();
        assert_eq!(
            within(r.first).await.unwrap().stop_reason,
            StopReason::EndTurn
        );
        gate.notify_one();
        eventually(|| r.control.queued() == 1).await;
        let hold = within(hold).await.unwrap();
        match esc {
            Esc::Pressed => press(&r.session, &r.go, esc).await,
            Esc::Not => drop(hold),
        }
        let steered = within(steered).await;
        assert!(given_back(esc, &steered), "{esc:?}: {steered:?}");
        assert_eq!(read(&r.model, "slow"), esc == Esc::Not, "{esc:?}");
        let log = r.log.lock().unwrap().clone();
        let ran = log.contains(&Asked::Human("[R] slow".into()));
        assert_eq!(
            ran,
            esc == Esc::Not,
            "{esc:?}: the person's, rewritten once: {log:?}"
        );
        assert!(!log.iter().any(|a| matches!(a, Asked::Gate(_))), "{log:?}");
        r.session.close().await;
    }
}

/// How the person stops the turn the conversation goes on with first.
#[derive(Debug, Clone, Copy)]
enum StopsIt {
    /// Through the session ([`Control::Interrupt`]).
    Session,
    /// On the control itself, as a host's own Ctrl+C does.
    Control,
    /// Not at all: the Wait call is let go.
    No,
}

/// The person's input starts a turn the conversation goes on with first
/// (a durable resume); the person stops that one, so the conversation puts
/// their input back on the control unread: it is given back, stopped
/// through the session or on the control. Without the stop it runs next.
#[tokio::test]
async fn the_turns_own_input_the_conversation_put_back_unread_is_given_back() {
    for stops in [StopsIt::Session, StopsIt::Control, StopsIt::No] {
        let go = Arc::new(Notify::new());
        let model = waits_then(&["went on", "typed answered"]);
        let wait = Tools::from_iter([ToolRef::new(Wait(go.clone()))]);
        let mut driven = Recorded::new(agent(&model, wait), 5);
        driven.resumes = true;
        let control = driven.agent.control();
        let session = start(driven, hub());
        let typed = session.send_input(Input::human("typed")).unwrap();
        eventually(|| model.requests().len() == 1).await;
        match stops {
            StopsIt::Session => within(session.control(Control::Interrupt)).await.unwrap(),
            StopsIt::Control => control.abort(),
            StopsIt::No => go.notify_one(),
        }
        let typed = within(typed).await;
        let esc = match stops {
            StopsIt::No => Esc::Not,
            StopsIt::Session | StopsIt::Control => Esc::Pressed,
        };
        assert!(given_back(esc, &typed), "{stops:?}: {typed:?}");
        assert_eq!(read(&model, "typed"), esc == Esc::Not, "{stops:?}");
        assert_eq!(
            control.queued(),
            0,
            "{stops:?}: nothing left on the control"
        );
        session.close().await;
    }
}
