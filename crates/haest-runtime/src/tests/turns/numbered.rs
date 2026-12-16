//! Each message main takes in names its number in the session file, also
//! when one step lands several (T177 B1): what the gate held and the
//! human's message, two arrivals steered in at once.

use std::sync::Arc;

use haest_core::{EventSink, LoopEvent, fs::MemFs};
use haest_tools::Inbox;

use super::held::held_after;
use crate::tests::hardcoded;

/// The user messages and haest's notes a turn told of, in order: each
/// one's text, and the number its event named (None: none).
#[derive(Default)]
struct Numbered(Vec<(String, Option<u64>)>);

impl Numbered {
    fn take(&mut self, ev: LoopEvent, number: Option<u64>) {
        match ev {
            LoopEvent::User { message } => self.0.push((message.content, number)),
            LoopEvent::Guard { text } => self.0.push((text, number)),
            _ => {}
        }
    }
}

impl EventSink for Numbered {
    fn emit(&mut self, ev: LoopEvent) {
        self.take(ev, None);
    }

    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        self.take(ev, Some(number));
    }
}

/// Every user message of `history` and the number the session file holds
/// it under.
fn numbers(rt: &crate::Runtime<impl crate::Ui>) -> Vec<(String, Option<u64>)> {
    let history = rt.agent().history();
    let numbers = rt.hooks().numbers_of(history);
    (history.iter().zip(numbers))
        .filter_map(|(m, n)| match m {
            haest_core::Message::User(u) => Some((u.content.clone(), n)),
            _ => None,
        })
        .collect()
}

/// A held turn lands haest's note, the held notice and the human's message
/// in one step: each event names its own message's number.
#[tokio::test]
async fn a_held_turns_messages_each_name_their_number() {
    let (mut rt, _, sender) = held_after(1, hardcoded(), Arc::new(MemFs::new())).await;
    sender.submit("job 1 exited".into());
    let first = rt.next_agent_turn().expect("the first agent turn runs");
    let _ = rt.run(first, &mut Numbered::default()).await;
    sender.submit("job 2 exited".into());
    assert_eq!(rt.next_agent_turn(), None, "past the cap the gate holds it");

    let mut told = Numbered::default();
    let _ = rt.human_turn("what happened?", &mut told).await;
    assert_eq!(told.0.len(), 3, "{:?}", told.0);
    assert!(told.0.iter().all(|(_, n)| n.is_some()), "{:?}", told.0);
    let all = numbers(&rt);
    assert_eq!(told.0[..], all[all.len() - 3..]);
}

/// Two arrivals steered into a running turn land at its next step, a
/// message each: each event names its own message's number. (Its model
/// and runtime are the session tests'.)
#[cfg(feature = "session")]
#[tokio::test]
async fn two_arrivals_steered_in_one_step_each_name_their_number() {
    use std::time::Duration;

    use haest_session::Hub;
    use haest_settings::QueuedInput;

    use crate::{
        inbox::inbox,
        tests::{
            queued_input::{ReadsOnce, with_the_mod},
            session::built,
        },
    };

    let (fs, settings) = with_the_mod(QueuedInput::Steer);
    let model = ReadsOnce::new();
    let mut rt = built(&fs, settings, model.clone(), &Hub::new("s1")).await;
    let (sender, queue) = inbox(rt.hooks(), 0);
    *rt.inbox_mut() = queue;
    let control = rt.agent().control();

    let mut told = Numbered::default();
    let turn = rt.human_turn("first", &mut told);
    let arrive = async {
        model.called().await;
        sender.submit("job 1 exited".into());
        sender.submit("job 2 exited".into());
        let steered = async {
            while control.queued() < 2 {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), steered)
            .await
            .expect("the arrivals were never steered in");
        model.go.notify_one();
    };
    let (end, ()) = tokio::join!(turn, arrive);
    assert_eq!(end.error, None);
    let users: Vec<_> = told.0.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(users, ["[REWRITTEN] first", "job 1 exited", "job 2 exited"]);
    assert!(told.0.iter().all(|(_, n)| n.is_some()), "{:?}", told.0);
    assert_eq!(told.0, numbers(&rt));
}
