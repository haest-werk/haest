//! The person's stop where it races what else moves: steering the turn is
//! landing (its media loading) when more arrives (T57 B1); inputs with the
//! same text from different senders (B1); a stop sent right after input,
//! before the driver claimed its turn (B2); a rewrite that never answers
//! ahead of another program's input (B3). Each with its twin without the
//! stop, where the input runs.

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{
    Agent, AgentDeps, AgentHooks, AgentOptions, MediaPart, Message, SharedDeps, ShutWorkspace,
    StopReason, ToolRef, Tools,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::{BOTH, Esc, Running, SlowMarks, given_back, read};
use crate::{
    Control, Input, SessionError, start,
    tests::{hub, support::*},
};

/// A host whose media for the steering "first" loads only once `release`
/// lets it go, after saying on `entered` that it began.
struct SlowMedia {
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl AgentHooks for SlowMedia {
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == "first" {
            self.entered.notify_one();
            self.release.notified().await;
        }
        (Vec::new(), Vec::new())
    }
}

/// B1: the person's steer "first" lands at a boundary, its media still
/// loading, when they steer "second"; then the turn makes another Wait
/// call, and the stop comes there. "second" was never read: it is given
/// back and never runs (it was counted as read by the steer that landed
/// meanwhile, answered as such and left queued, to run). Without the stop
/// it lands at the next boundary.
#[tokio::test]
async fn a_steer_sent_while_an_earlier_one_lands_is_its_own() {
    for esc in BOTH {
        let (go, entered, release) = (Arc::default(), Arc::default(), Arc::default());
        let model = ScriptedProvider::new([
            tool_answer(&[("c1", "Wait", json!({}))]),
            tool_answer(&[("c2", "Wait", json!({}))]),
            text_answer("read the second"),
        ]);
        let hooks = SlowMedia {
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
        };
        let shared = SharedDeps::new(model.resolver(), "/", ShutWorkspace);
        let wait = Tools::from_iter([ToolRef::new(Wait(Arc::clone(&go)))]);
        let deps = AgentDeps::new(shared, wait, "").with_hooks(hooks);
        let agent = Agent::new(deps, AgentOptions::new("scripted:m"));
        let control = agent.control();
        let session = start(Recorded::new(agent, 5), hub());
        let turn = session.send_input(Input::human("wait")).unwrap();
        eventually(|| model.requests().len() == 1).await;
        let first = session.send_input(Input::human("first")).unwrap();
        eventually(|| control.queued() == 1).await;
        go.notify_one();
        within(entered.notified()).await;
        let second = session.send_input(Input::human("second")).unwrap();
        eventually(|| control.queued() == 1).await;
        release.notify_one();
        eventually(|| model.requests().len() == 2).await;
        match esc {
            Esc::Pressed => within(session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => go.notify_one(),
        }
        let _ = within(turn).await.unwrap();
        let first = within(first).await.unwrap();
        assert!(read(&model, "first"), "{esc:?}: {first:?}");
        let second = within(second).await;
        assert!(given_back(esc, &second), "{esc:?}: {second:?}");
        assert_eq!(read(&model, "second"), esc == Esc::Not, "{esc:?}");
        assert_eq!(control.queued(), 0, "{esc:?}: nothing left to run");
        session.close().await;
    }
}

/// B1: another program's input and the person's carry the same text, with
/// an arrival between them, all unread at the stop. The person's is given
/// back, by its own entry: the program's and the arrival run next in the
/// order they came (the program's first), not the person's in its place.
#[tokio::test]
async fn equal_texts_from_two_senders_are_told_apart() {
    let r = Running::in_the_model_call(&["for the rest"]).await;
    let theirs = r.session.send_input(Input::agent("same")).unwrap();
    eventually(|| r.control.queued() == 1).await;
    r.control.steer("between");
    let mine = r.session.send_input(Input::human("same")).unwrap();
    eventually(|| r.control.queued() == 3).await;
    within(r.session.control(Control::Interrupt)).await.unwrap();
    let _ = within(r.first).await.unwrap();
    assert!(matches!(within(mine).await, Err(SessionError::Unread)));
    let theirs = within(theirs).await.unwrap();
    assert_eq!(theirs.stop_reason, StopReason::EndTurn, "it ran next");
    let last = r.model.requests().last().cloned().expect("the next turn");
    let ran: Vec<&str> = (last.messages.iter())
        .filter_map(|m| match m {
            Message::User(u) => Some(u.content.as_str()),
            _ => None,
        })
        .collect();
    // A message each (T177): the program's, then the arrival.
    assert!(ran.ends_with(&["same", "between"]), "{ran:?}");
    r.session.close().await;
}

/// B2: the person sends input and stops right after, before the driver
/// claimed a turn for it: the stop finds it still waiting and gives it
/// back, so it never starts. Without the stop it runs.
#[tokio::test]
async fn a_stop_sent_before_the_turn_began_gives_its_input_back() {
    for esc in BOTH {
        let model = answers(&["typed answered"]);
        let session = start(Recorded::new(agent(&model, Tools::new()), 5), hub());
        let typed = session.send_input(Input::human("typed")).unwrap();
        if esc == Esc::Pressed {
            within(session.control(Control::Interrupt)).await.unwrap();
        }
        let typed = within(typed).await;
        assert!(given_back(esc, &typed), "{esc:?}: {typed:?}");
        assert_eq!(read(&model, "typed"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}

/// Round 2 C-B1: input sent, a stop, then more input, all before the
/// driver took any of them: the stop gives back what was sent before it
/// and nothing after. The later input runs. Without the stop both run.
#[tokio::test]
async fn a_stop_gives_back_only_what_came_before_it() {
    for esc in BOTH {
        let model = answers(&["answered", "answered again"]);
        let session = start(Recorded::new(agent(&model, Tools::new()), 5), hub());
        let before = session.send_input(Input::human("before")).unwrap();
        // Both reach the driver in one batch: the stop's command is sent on
        // its first poll, the later input right after, before the driver runs.
        let (stopped, after) = within(async {
            tokio::join!(
                async {
                    match esc {
                        Esc::Pressed => session.control(Control::Interrupt).await,
                        Esc::Not => Ok(()),
                    }
                },
                futures::future::lazy(|_| session.send_input(Input::human("after")).unwrap()),
            )
        })
        .await;
        stopped.unwrap();
        let before = within(before).await;
        assert!(given_back(esc, &before), "{esc:?}: {before:?}");
        let after = within(after).await.unwrap();
        assert_eq!(after.stop_reason, StopReason::EndTurn, "{esc:?}: {after:?}");
        assert!(read(&model, "after"), "{esc:?}: the later input ran");
        assert_eq!(read(&model, "before"), esc == Esc::Not, "{esc:?}");
        session.close().await;
    }
}

/// B3: the person's steer is still being rewritten (its rewrite has not
/// answered), and another program's input comes after it. The stop gives
/// the person's back and drops its rewrite: the program's goes in after
/// the stopped turn and runs next instead of waiting behind a rewrite that
/// never ends. Without the stop the rewrite answers and both are read.
#[tokio::test]
async fn a_given_back_rewrite_holds_up_nothing_behind_it() {
    for esc in BOTH {
        let gate = Arc::new(Notify::new());
        let rewriter = SlowMarks(Arc::clone(&gate));
        // Without the stop the person's runs as their turn, and the
        // program's, left on the control, lands in it after its answer.
        let r = Running::start(&["first done", "after", "theirs read"], |d| {
            d.rewriter = Some(rewriter.into());
        })
        .await;
        let mine = r.session.send_input(Input::human("slow mine")).unwrap();
        let theirs = r.session.send_input(Input::agent("theirs")).unwrap();
        let _ = within(r.session.snapshot()).await.unwrap();
        match esc {
            Esc::Pressed => within(r.session.control(Control::Interrupt)).await.unwrap(),
            Esc::Not => {
                gate.notify_one();
                r.go.notify_one();
            }
        }
        let _ = within(r.first).await.unwrap();
        let mine = within(mine).await;
        assert!(given_back(esc, &mine), "{esc:?}: {mine:?}");
        let theirs = within(theirs).await.unwrap();
        assert_ne!(
            theirs.stop_reason,
            StopReason::Aborted,
            "{esc:?}: {theirs:?}"
        );
        assert!(read(&r.model, "theirs"), "{esc:?}");
        assert_eq!(read(&r.model, "slow mine"), esc == Esc::Not, "{esc:?}");
        r.session.close().await;
    }
}
