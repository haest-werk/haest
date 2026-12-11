//! A text's phase in the session file.

use super::*;
use crate::messages::{AssistantMessage, AssistantPart, TextPhase};

/// A progress note's phase is written to the file and is there after a
/// resume, so a resumed conversation still tells it from an answer.
#[tokio::test]
async fn a_text_phase_survives_a_resume() {
    let fs = Arc::new(ModeFs::default());
    let s = store(&fs);
    s.create("c1", Path::new("/x"), 0).await.unwrap();
    let mut answer = AssistantMessage::start("go", "muse-ember-1.1-free");
    answer.content = vec![AssistantPart::Text {
        text: "Listing the directory.".into(),
        phase: Some(TextPhase::Commentary),
    }];
    s.append(&SessionRecord::Message {
        t: 1,
        n: None,
        message: Message::Assistant(answer.clone()),
    });
    s.flush().await.unwrap();
    let back = store(&fs).load().await.unwrap();
    assert_eq!(back.messages, [Message::Assistant(answer)]);
    assert!(matches!(&back.messages[0], Message::Assistant(a) if a.is_commentary_only()));
}
