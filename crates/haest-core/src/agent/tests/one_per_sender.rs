//! T177: one user message per sender. A turn's input parts and the inputs
//! steered into one step each land as a user message of their own, in
//! order; haest's own note lands as the loop's own message, told as a
//! notice, never inside someone else's message.

use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::{
    agent::{InputPart, TurnInput},
    messages::{MediaKind, MediaPart, Nudge, UserMessage},
};

const NOTICE: &str = "<task-notification>\n<summary>Background command \"sleep\" completed</summary>\n</task-notification>";

/// What each told event says: a sender's message, or the loop's notice.
fn told(events: &[LoopEvent]) -> Vec<(&'static str, &str)> {
    let told = events.iter().filter_map(|e| match e {
        LoopEvent::User { message } => Some(("user", message.content.as_str())),
        LoopEvent::Guard { text } => Some(("guard", text.as_str())),
        _ => None,
    });
    told.collect()
}

/// Every user message of `history`: its text, and whose (None: a sender's).
fn users(history: &[Message]) -> Vec<(&str, Option<Nudge>)> {
    let users = history.iter().filter_map(|m| match m {
        Message::User(u) => Some((u.content.as_str(), u.nudge)),
        _ => None,
    });
    users.collect()
}

/// A turn's input of several parts: each lands as its own user message,
/// in order, the note as the loop's own (told as a notice), and the
/// human's message holds exactly what they typed.
#[tokio::test]
async fn each_part_of_a_turns_input_is_its_own_message() {
    let p = ScriptedProvider::new([text_answer("ok")]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let input = TurnInput::new()
        .with_note("held for you:")
        .with_message(NOTICE)
        .with_message("what happened?");
    let mut events = Vec::new();
    let end = agent.run(input, &mut events).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(
        told(&events),
        [
            ("guard", "held for you:"),
            ("user", NOTICE),
            ("user", "what happened?")
        ]
    );
    assert_eq!(
        users(agent.history()),
        [
            ("held for you:", Some(Nudge::Guard)),
            (NOTICE, None),
            ("what happened?", None)
        ]
    );
    // The model reads them as three messages too.
    let sent = &p.requests()[0].messages;
    assert_eq!(roles(sent), ["user", "user", "user"]);
}

/// A plain text is one message, as before; an input with no part lands
/// nothing: the turn begins on the history as it is (here one that ends in
/// a tool's result, which the model answers).
#[tokio::test]
async fn a_plain_text_is_one_message_and_no_part_lands_nothing() {
    let p = ScriptedProvider::new([
        echo("a", serde_json::json!({"v": "1"})),
        text_answer("done"),
        text_answer("again"),
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let _ = agent.run("hi", &mut Vec::<LoopEvent>::new()).await;
    assert_eq!(users(agent.history()), [("hi", None)]);
    // The answer after the result dropped: the history ends in the result.
    agent.history_mut().pop();
    assert_eq!(roles(agent.history()), ["user", "assistant", "tool"]);
    let mut events = Vec::new();
    let _ = agent.run(TurnInput::new(), &mut events).await;
    assert!(told(&events).is_empty(), "{events:?}");
    assert_eq!(
        roles(agent.history()),
        ["user", "assistant", "tool", "assistant"]
    );
}

/// T177 bug 2: a human's text and a job's notice steered in the same step
/// land as two user messages, in the order steered; the human's holds
/// only their text. A note steered in lands as the loop's own.
#[tokio::test]
async fn inputs_steered_in_one_step_land_one_message_each() {
    let p = ScriptedProvider::new([
        echo("a", serde_json::json!({"v": "1"})),
        text_answer("done"),
    ]);
    let (mut agent, _) = agent_with(&p, Opts::default());
    let control = agent.control();
    let mut steered = false;
    let mut events = Vec::new();
    let mut sink = |ev: LoopEvent| {
        if matches!(ev, LoopEvent::Assistant { .. }) && !steered {
            steered = true;
            control.steer(NOTICE);
            control.steer(InputPart::Note("haest's own".into()));
            control.steer("also check the logs");
        }
        events.push(ev);
    };
    let end = agent.run("go", &mut sink).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
    assert_eq!(
        told(&events),
        [
            ("user", "go"),
            ("user", NOTICE),
            ("guard", "haest's own"),
            ("user", "also check the logs")
        ]
    );
    assert_eq!(
        roles(agent.history()),
        [
            "user",
            "assistant",
            "tool",
            "user",
            "user",
            "user",
            "assistant"
        ]
    );
    assert_eq!(
        users(agent.history())[1..],
        [
            (NOTICE, None),
            ("haest's own", Some(Nudge::Guard)),
            ("also check the logs", None)
        ]
    );
}

/// Media is attached to each sender's message on its own, and loaded for
/// every part before the first lands; haest's own note gets none.
#[tokio::test]
async fn each_message_gets_its_own_media_and_a_note_none() {
    /// How many texts it attached media to, and what happened in order:
    /// `attach <text>`, or `landed` as a message entered history.
    struct Attaches(AtomicUsize, Mutex<Vec<String>>);
    #[async_trait]
    impl AgentHooks for Attaches {
        fn on_message(&self, _: &Message) {
            self.1.lock().unwrap().push("landed".into());
        }

        async fn attach_media(
            &self,
            text: &str,
            _: &tokio_util::sync::CancellationToken,
        ) -> (Vec<MediaPart>, Vec<String>) {
            self.0.fetch_add(1, Ordering::SeqCst);
            self.1.lock().unwrap().push(format!("attach {text}"));
            let media = MediaPart {
                kind: MediaKind::Image,
                media_type: "image/png".into(),
                data: String::new(),
                name: format!("{text}.png"),
            };
            (vec![media], Vec::new())
        }
    }
    let p = ScriptedProvider::new([text_answer("ok")]);
    let (agent, _) = agent_with(&p, Opts::default());
    let hooks = Arc::new(Attaches(AtomicUsize::new(0), Mutex::default()));
    let mut agent = agent;
    agent.map_deps(|d| d.with_hooks(hooks.clone()));
    let input = TurnInput::new()
        .with_message("a")
        .with_note("n")
        .with_message("b");
    let _ = agent.run(input, &mut Vec::<LoopEvent>::new()).await;
    assert_eq!(hooks.0.load(Ordering::SeqCst), 2, "the note is not asked");
    // Every part's media loaded before the first part landed.
    let order = hooks.1.lock().unwrap().clone();
    assert_eq!(
        order[..5],
        ["attach a", "attach b", "landed", "landed", "landed"]
    );
    let names: Vec<Vec<&str>> = (agent.history().iter())
        .filter_map(|m| match m {
            Message::User(UserMessage { media, .. }) => {
                Some(media.iter().map(|m| m.name.as_str()).collect())
            }
            _ => None,
        })
        .collect();
    assert_eq!(names, [vec!["a.png"], vec![], vec!["b.png"]]);
}
