use super::*;
use crate::{link::Unsent, model::approval_queue};
use haest::transport::TransportError;

fn frame(line: &str) -> Event {
    let frame: haest::session::Frame = serde_json::from_str(line).unwrap();
    Event::Frame {
        sid: frame.sid.clone(),
        frame: Box::new(frame),
    }
}

fn store_with_an_ask() -> Store {
    let mut store = Store::new(PathBuf::from("/x"), Link::detached());
    let found = Found {
        sid: "s1".into(),
        session: "a".into(),
        model: "p:m".into(),
        pid: 1,
        access: Access::Command,
        started_ms: 1,
    };
    store.apply(Event::Sessions(vec![found.clone()]));
    store.apply(Event::Attached {
        sid: "s1".into(),
        found,
    });
    store.apply(frame(
        r#"{"v":1,"sid":"s1","seq":5,"ts":10,"path":["main"],"type":"approval_ask","ask":1,"toolName":"Bash","description":"d","preview":"rm -rf x","key":null}"#,
    ));
    store
}

// Found in the screenshots: a lost haest's ask stayed in the queue
// ("1 waiting"), though nothing can answer it.
#[test]
fn a_lost_connection_takes_its_asks_out_of_the_queue() {
    let mut store = store_with_an_ask();
    assert_eq!(approval_queue(&store.sessions).len(), 1);
    store.apply(Event::Lost {
        sid: "s1".into(),
        why: "gone".into(),
    });
    assert!(approval_queue(&store.sessions).is_empty());
}

// And reconnecting follows the stream from its start, so an ask the
// haest still waits on arrives again (from after the last seq it would
// be skipped).
#[test]
fn reconnecting_rebuilds_the_session_so_a_pending_ask_returns() {
    let mut store = store_with_an_ask();
    store.apply(Event::Lost {
        sid: "s1".into(),
        why: "gone".into(),
    });
    store.reconnect("s1");
    let s = store.session("s1").unwrap();
    assert_eq!(
        (s.conn.clone(), s.last_seq, s.model.as_str()),
        (Conn::Connecting, 0, "p:m")
    );
    store.apply(frame(
        r#"{"v":1,"sid":"s1","seq":5,"ts":10,"path":["main"],"type":"approval_ask","ask":1,"toolName":"Bash","description":"d","preview":"rm -rf x","key":null}"#,
    ));
    assert_eq!(approval_queue(&store.sessions).len(), 1);
}

/// Why the connection was lost is a haest's reply error: the lost banner
/// draws it, so a bidi override in it shows as its escape.
#[test]
fn why_a_connection_was_lost_shows_what_could_hide_part_of_it() {
    let mut store = store_with_an_ask();
    store.apply(Event::Lost {
        sid: "s1".into(),
        why: "the stream was refused: \u{202e}gone\u{2066}\0".into(),
    });
    let conn = store.session("s1").unwrap().conn.clone();
    let Conn::Lost(why) = conn else {
        panic!("not lost: {conn:?}")
    };
    assert_eq!(why, r"the stream was refused: \u{202e}gone\u{2066}\u{0}");
}

fn turn_replied(
    store: &mut Store,
    sent: u64,
    result: Result<Option<serde_json::Value>, LinkError>,
) {
    let text = format!("typed {sent}");
    let tag = Tag::Turn { sent, text };
    let sid = "s1".into();
    store.apply(Event::Reply { sid, tag, result });
}

/// Turns sent from here that the person's stop gave back unread come
/// back for the composer, in the order they were sent whatever order
/// their replies came in, once. A turn that ran, or one refused for
/// any other reason, gives nothing back.
#[test]
fn turns_the_stop_gave_back_unread_come_back_for_the_composer_in_the_order_sent() {
    let mut store = store_with_an_ask();
    for sent in [2, 1] {
        let why = "stopped".into();
        turn_replied(&mut store, sent, Err(LinkError::Unread { why }));
    }
    let back = [(1, "typed 1".to_owned()), (2, "typed 2".to_owned())];
    assert_eq!(store.take_given_back(), back);
    assert_eq!(store.take_given_back(), [], "once");

    turn_replied(&mut store, 3, Ok(None));
    let why = "no".into();
    turn_replied(&mut store, 4, Err(LinkError::Refused { why }));
    assert_eq!(store.take_given_back(), []);
}

/// What the stop gave back outlives a lost connection (the session is
/// rebuilt), and goes with a detach.
#[test]
fn texts_given_back_survive_a_reconnect_and_go_with_a_detach() {
    let mut store = store_with_an_ask();
    let why = "stopped".into();
    turn_replied(&mut store, 1, Err(LinkError::Unread { why }));
    store.reconnect("s1");
    assert_eq!(store.take_given_back(), [(1, "typed 1".to_owned())]);
    let why = "stopped".into();
    turn_replied(&mut store, 2, Err(LinkError::Unread { why }));
    store.detach("s1");
    store.attach("s1");
    assert_eq!(store.take_given_back(), []);
}

/// Round 4 U2: a turn that never reached its haest (its connection did
/// not open) comes back for the composer like one given back unread, and
/// the person is told why. It was only noted as refused, the text gone
/// from the composer the window had cleared.
#[test]
fn a_turn_that_never_reached_its_haest_comes_back_for_the_composer() {
    let mut store = store_with_an_ask();
    let source = Unsent::Connect {
        source: TransportError::HelloTimeout,
    };
    turn_replied(&mut store, 1, Err(LinkError::NotSent { source }));
    assert_eq!(store.take_given_back(), [(1, "typed 1".to_owned())]);
    let main = store
        .session("s1")
        .unwrap()
        .stream(crate::model::MAIN)
        .unwrap();
    let warned = (main.items.iter()).any(|i| {
        matches!(
            &i.kind,
            crate::model::ItemKind::Notice {
                level: NoticeLevel::Warning,
                ..
            }
        )
    });
    assert!(warned, "the person is told why");
}

/// Round 5 UI N8: an answer that never reached its haest leaves the ask
/// open, to be answered again, and says why. It took the ask out of the
/// queue, though the haest still waits on it.
#[test]
fn an_answer_that_was_not_sent_leaves_its_ask_open() {
    let mut store = store_with_an_ask();
    let ask = AskId::Approval(1);
    let answer = Answer::Allow;
    if let Some(s) = store.session_mut("s1") {
        s.answering(ask, answer);
    }
    let source = Unsent::Connect {
        source: TransportError::HelloTimeout,
    };
    store.apply(Event::Reply {
        sid: "s1".into(),
        tag: Tag::Answer(ask, answer),
        result: Err(LinkError::NotSent { source }),
    });
    let queue = approval_queue(&store.sessions);
    assert_eq!(queue.len(), 1, "the haest still waits on it");
    assert_eq!(queue[0].1.answering, None, "it can be answered again");
}
