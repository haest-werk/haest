//! A message record that does not land (a full disk): the numbers the
//! events named stay the ones the file holds, with a gap where it failed.

use haest_core::{now_ms, session::SessionRecord};

use super::{faulty::Faulty, *};

/// Message 3 never landed. The next turn's events still name the numbers
/// their records carry, so a rewind to one cuts there, not one message on.
#[tokio::test]
async fn a_message_that_did_not_land_leaves_a_gap_and_shifts_nothing() {
    let model = ScriptedProvider::new([text_answer("one"), text_answer("two")]);
    let disk = Faulty::new();
    let mut rt = built(disk.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    disk.refuse(Some(""));
    rt.hooks().append(&SessionRecord::Message {
        t: now_ms(),
        n: None,
        message: Message::user("lost"),
    });
    rt.hooks().flush().await;
    disk.refuse(None);
    assert_eq!(
        turn(&mut rt, "second").await,
        [("user", Some(4)), ("assistant", Some(5))]
    );

    rt.rewind(&rt.session_id(), 4).await.unwrap();
    assert_eq!(texts(rt.agent().history()), ["first", "one", "second"]);
    let file = file_text(&disk.mem, &rt).await;
    assert_eq!(texts(&replay(&file).messages), ["first", "one", "second"]);
}

/// The last message's write tore (half its line landed, its number with
/// it), then the run ended. A resume reads the number in the torn line, so
/// the next message takes the one after it: a peer that heard of message 3
/// never finds another message under that number.
#[tokio::test]
async fn a_number_torn_at_the_tail_is_never_handed_out_again_after_a_restart() {
    let model = ScriptedProvider::new([text_answer("one"), text_answer("two")]);
    let disk = Faulty::new();
    let mut rt = built(disk.clone(), &model, Resume::New).await;
    turn(&mut rt, "first").await;
    disk.tear();
    disk.refuse(Some(""));
    rt.hooks().append(&SessionRecord::Message {
        t: now_ms(),
        n: None,
        message: Message::user("torn"),
    });
    rt.hooks().flush().await;
    disk.refuse(None);
    let id = rt.session_id();
    drop(rt);

    let mut back = built(disk.clone(), &model, Resume::Id(id)).await;
    assert_eq!(texts(back.agent().history()), ["first", "one"]);
    assert_eq!(
        turn(&mut back, "second").await,
        [("user", Some(4)), ("assistant", Some(5))]
    );
}
