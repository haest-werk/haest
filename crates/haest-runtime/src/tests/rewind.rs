//! A conversation cut back to one of its messages: each event names the
//! message it put in the session file by number, a rewind to one drops what
//! came after it from what the model reads next, and a resume keeps the cut.

use std::sync::Arc;

use haest_core::{
    EventSink, LoopEvent, Message,
    fs::{Fs, FsRef, MemFs},
    session::{RewindError, replay},
    testing::{ScriptedProvider, text_answer},
};

use super::hardcoded;
use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

mod cases;
pub(in crate::tests) mod faulty;
mod gaps;
mod landing;

async fn built(
    fs: impl Into<FsRef>,
    model: &ScriptedProvider,
    resume: Resume,
) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(hardcoded(), World::files(fs))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap()
}

/// What a turn emitted: each message event's kind and the number it came
/// with.
#[derive(Default)]
struct Named(Vec<(&'static str, Option<u64>)>);

impl Named {
    fn note(&mut self, ev: &LoopEvent, number: Option<u64>) {
        let kind = match ev {
            LoopEvent::User { .. } => "user",
            LoopEvent::Assistant { .. } => "assistant",
            LoopEvent::ToolResult { .. } => "tool_result",
            LoopEvent::Guard { .. } => "guard",
            _ => return,
        };
        self.0.push((kind, number));
    }
}

impl EventSink for Named {
    fn emit(&mut self, ev: LoopEvent) {
        self.note(&ev, None);
    }
    fn emit_numbered(&mut self, ev: LoopEvent, number: u64) {
        self.note(&ev, Some(number));
    }
}

async fn turn(rt: &mut Runtime<Recorded>, text: &str) -> Vec<(&'static str, Option<u64>)> {
    let mut named = Named::default();
    let end = rt.human_turn(text, &mut named).await;
    assert_eq!(end.error, None, "{end:?}");
    named.0
}

fn texts(messages: &[Message]) -> Vec<String> {
    (messages.iter())
        .map(|m| match m {
            Message::User(u) => u.content.clone(),
            Message::Assistant(a) => a.text(),
            _ => String::new(),
        })
        .collect()
}

async fn file_text(fs: &MemFs, rt: &Runtime<Recorded>) -> String {
    rt.hooks().flush().await;
    let path = format!("/data/sessions/{}.jsonl", rt.session_id());
    fs.read_to_string(std::path::Path::new(&path))
        .await
        .unwrap()
}

#[tokio::test]
async fn each_event_names_its_message_by_its_number_in_the_session_file() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([text_answer("one"), text_answer("two")]);
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    assert_eq!(
        turn(&mut rt, "first").await,
        [("user", Some(1)), ("assistant", Some(2))]
    );
    assert_eq!(
        turn(&mut rt, "second").await,
        [("user", Some(3)), ("assistant", Some(4))]
    );
    assert_eq!(replay(&file_text(&fs, &rt).await).numbered, 4);
}

#[tokio::test]
async fn a_rewind_drops_what_came_after_its_message_now_and_in_a_resume() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        text_answer("one"),
        text_answer("two"),
        text_answer("three"),
        text_answer("four"),
    ]);
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    turn(&mut rt, "second").await;

    assert_eq!(rt.rewind(&rt.session_id(), 2).await.unwrap(), 2);
    assert_eq!(texts(rt.agent().history()), ["first", "one"]);
    // The next message takes the next number, never a dropped one's.
    assert_eq!(
        turn(&mut rt, "third").await,
        [("user", Some(5)), ("assistant", Some(6))]
    );
    let sent = model.requests().last().unwrap().messages.clone();
    assert_eq!(texts(&sent), ["first", "one", "third"]);

    let id = rt.session_id();
    rt.hooks().flush().await;
    drop(rt);
    let mut back = built(fs.clone(), &model, Resume::Id(id)).await;
    assert_eq!(
        texts(back.agent().history()),
        ["first", "one", "third", "three"]
    );
    assert_eq!(
        turn(&mut back, "fourth").await,
        [("user", Some(7)), ("assistant", Some(8))]
    );
}

#[tokio::test]
async fn a_rewind_to_a_message_the_session_lacks_is_refused_and_cuts_nothing() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([text_answer("one")]);
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    let before = file_text(&fs, &rt).await;

    let refused = rt.rewind(&rt.session_id(), 9).await;
    assert!(
        matches!(refused, Err(RewindError::UnknownMessage { number: 9 })),
        "{refused:?}"
    );
    assert_eq!(texts(rt.agent().history()), ["first", "one"]);
    assert_eq!(file_text(&fs, &rt).await, before, "nothing written");
}

/// The new session after a /clear numbers from 1 again, so message 1 of
/// the old session and message 1 of the new one are different messages: a
/// rewind says which session it means, and one that names the old session
/// is refused rather than cutting the new one.
#[tokio::test]
async fn a_cleared_conversation_numbers_its_new_session_from_one() {
    let fs = Arc::new(MemFs::new());
    let model =
        ScriptedProvider::new([text_answer("one"), text_answer("two"), text_answer("three")]);
    let mut rt = built(fs.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    let old = rt.session_id();
    rt.clear().await.unwrap();
    assert_eq!(
        turn(&mut rt, "again").await,
        [("user", Some(1)), ("assistant", Some(2))]
    );
    turn(&mut rt, "more").await;
    let before = file_text(&fs, &rt).await;

    let refused = rt.rewind(&old, 1).await;
    assert!(
        matches!(&refused, Err(RewindError::OtherSession { asked, current })
            if *asked == old && *current == rt.session_id()),
        "{refused:?}"
    );
    assert_eq!(
        texts(rt.agent().history()),
        ["again", "two", "more", "three"]
    );
    assert_eq!(file_text(&fs, &rt).await, before, "nothing written");
    // The new session's own number cuts it.
    assert_eq!(rt.rewind(&rt.session_id(), 2).await.unwrap(), 2);
    assert_eq!(texts(rt.agent().history()), ["again", "two"]);
}
