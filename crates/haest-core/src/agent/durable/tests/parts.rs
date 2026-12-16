//! T177: a durable run's input of several parts lands each as a user
//! message of its own, as a plain run does; and when a second start's
//! input is the same.

use super::*;
use crate::{
    agent::{InputPart, TurnInput},
    messages::{Nudge, StopReason},
    run::{RunError, Served, turn_input_hash},
    testing::text_answer,
};

fn held_then_typed() -> TurnInput {
    TurnInput::new()
        .with_note("held for you:")
        .with_message("<task-notification>job 1 ended</task-notification>")
        .with_message("what happened?")
}

/// Each part is its own message in history and in the run's records, the
/// note the loop's own, told as a notice; a second start with the same
/// parts returns the stored result.
#[tokio::test]
async fn each_part_of_a_durable_runs_input_is_its_own_message() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let mut events = no_events();
    let first = (agent
        .run_durable(&key, held_then_typed(), &mut events)
        .await)
        .unwrap();
    assert_eq!(first.stop_reason, StopReason::EndTurn);
    let told: Vec<_> = (events.iter())
        .filter_map(|e| match e {
            LoopEvent::User { message } => Some(("user", message.content.as_str())),
            LoopEvent::Guard { text } => Some(("guard", text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        told,
        [
            ("guard", "held for you:"),
            ("user", "<task-notification>job 1 ended</task-notification>"),
            ("user", "what happened?"),
        ]
    );
    let users: Vec<_> = (agent.history().iter())
        .filter_map(|m| match m {
            Message::User(u) => Some((u.content.as_str(), u.nudge)),
            _ => None,
        })
        .collect();
    assert_eq!(
        users,
        [
            ("held for you:", Some(Nudge::Guard)),
            ("<task-notification>job 1 ended</task-notification>", None),
            ("what happened?", None),
        ]
    );
    let recorded = (store.lines(&key).iter())
        .filter_map(|l| serde_json::from_str::<SessionRecord>(l).ok())
        .filter(|r| {
            matches!(
                r,
                SessionRecord::Message {
                    message: Message::User(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(recorded, 3, "one record per part");

    let again = (agent
        .run_durable(&key, held_then_typed(), &mut no_events())
        .await)
        .unwrap();
    assert_eq!(again.served, Served::Stored);
    assert_eq!(p.requests().len(), 1);
}

/// The same input is the same parts, of the same kinds, in the same
/// order: another order, or a note where a message was, is refused.
#[tokio::test]
async fn parts_in_another_order_or_of_another_kind_are_another_input() {
    let store = MemoryRunStore::new();
    let key = RunKey::new("job");
    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let input = TurnInput::new().with_message("a").with_message("b");
    (agent
        .run_durable(&key, input.clone(), &mut no_events())
        .await)
        .unwrap();
    let swapped = TurnInput::new().with_message("b").with_message("a");
    let noted = TurnInput::new().with_note("a").with_message("b");
    let joined = TurnInput::from("a\n\nb");
    for other in [swapped, noted, joined] {
        let refused = agent
            .run_durable(&key, other.clone(), &mut no_events())
            .await;
        assert!(
            matches!(refused, Err(RunError::InputMismatch { .. })),
            "{other:?}: {refused:?}"
        );
    }
    let same = (agent.run_durable(&key, input, &mut no_events()).await).unwrap();
    assert_eq!(same.served, Served::Stored);
}

/// T177 B2: a process that stopped between two parts' records left a run
/// whose messages are the input's first parts. Started again on the same
/// input, the rest lands before the model is asked: the human's message,
/// last in a held turn, is never lost.
#[tokio::test]
async fn a_run_stopped_between_two_parts_lands_the_rest_on_the_same_input() {
    let input = held_then_typed();
    let key = RunKey::new("job");
    let note = Message::User(crate::messages::UserMessage::nudged(
        "held for you:",
        Nudge::Guard,
    ));
    let store = MemoryRunStore::new();
    let sink = crate::run::RunStore::sink(&store, &key);
    for record in [
        SessionRecord::Run {
            t: 1,
            key: key.clone(),
            input_hash: turn_input_hash(&input),
            base: 0,
        },
        SessionRecord::Message {
            t: 2,
            n: None,
            message: note,
        },
    ] {
        sink.append(&record);
    }

    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    let run = (agent.run_durable(&key, input, &mut no_events()).await).unwrap();
    assert_eq!(run.served, Served::Resumed);
    let asked = &p.requests()[0].messages;
    let users: Vec<_> = (asked.iter())
        .filter_map(|m| match m {
            Message::User(u) => Some((u.content.as_str(), u.nudge)),
            _ => None,
        })
        .collect();
    assert_eq!(
        users,
        [
            ("held for you:", Some(Nudge::Guard)),
            ("<task-notification>job 1 ended</task-notification>", None),
            ("what happened?", None),
        ]
    );
}

/// A host that says every message's link failed: its note follows the
/// text ([`AgentHooks::attach_media`](crate::deps::AgentHooks::attach_media)).
struct LinkFails;

#[async_trait]
impl crate::deps::AgentHooks for LinkFails {
    async fn attach_media(
        &self,
        _: &str,
        _: &tokio_util::sync::CancellationToken,
    ) -> (Vec<crate::messages::MediaPart>, Vec<String>) {
        (Vec::new(), vec!["[the link could not be fetched]".into()])
    }
}

/// T177 R1: a part landed with the host's note after its text (a link
/// that failed) is still that part: the rest of the input lands, not lost.
#[tokio::test]
async fn a_landed_part_with_the_hosts_note_after_it_still_lands_the_rest() {
    let input = TurnInput::new().with_message("a").with_message("b");
    let key = RunKey::new("job");
    let host = Arc::new(LinkFails);
    let cancel = tokio_util::sync::CancellationToken::new();
    let landed = crate::media::user_message("a", host.as_ref(), &cancel).await;
    assert_ne!(landed.content, "a", "the note follows the text");
    let store = MemoryRunStore::new();
    let sink = crate::run::RunStore::sink(&store, &key);
    for record in [
        SessionRecord::Run {
            t: 1,
            key: key.clone(),
            input_hash: turn_input_hash(&input),
            base: 0,
        },
        SessionRecord::Message {
            t: 2,
            n: None,
            message: Message::User(landed),
        },
    ] {
        sink.append(&record);
    }

    let p = ScriptedProvider::new([text_answer("done")]);
    let (mut agent, _) = durable(&p, &store, &[], None);
    agent.map_deps(|d| d.with_hooks(host.clone()));
    let run = (agent.run_durable(&key, input, &mut no_events()).await).unwrap();
    assert_eq!(run.served, Served::Resumed);
    let asked: Vec<_> = (p.requests()[0].messages.iter())
        .filter_map(|m| match m {
            Message::User(u) => Some(u.content.clone()),
            _ => None,
        })
        .collect();
    let note = "[the link could not be fetched]";
    assert_eq!(asked, [format!("a\n\n{note}"), format!("b\n\n{note}")]);
}

/// A single sender's message hashes as its text did before inputs had
/// parts, so a run an older haest started on a text still matches it.
#[test]
fn one_message_hashes_as_its_text() {
    assert_eq!(turn_input_hash(&"go".into()), input_hash("go"));
    let note = TurnInput::from(InputPart::Note("go".into()));
    assert_ne!(turn_input_hash(&note), input_hash("go"));
    assert_ne!(turn_input_hash(&TurnInput::new()), input_hash(""));
}
