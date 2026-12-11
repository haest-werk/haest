use std::path::Path;

use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _},
    net::{UnixListener, UnixStream},
};

use super::*;

/// A scratch dir under /tmp (a socket's path has to fit in 104 bytes),
/// removed when this drops, a failed assertion's unwinding included.
struct Scratch(PathBuf);

impl Scratch {
    /// `/tmp/haest-gui-<name>-<pid>`, empty.
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(format!("/tmp/haest-gui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A haest as discovery sees it: a discovery file beside a socket that
/// says `hello` to whoever connects, then hands each connection (its
/// number, from 1) to `serve`. `dir` is absolute.
fn fake_haest_serving<F>(
    dir: &Path,
    sid: &str,
    serve: impl Fn(usize, UnixStream) -> F + Send + 'static,
) -> tokio::task::JoinHandle<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    std::fs::create_dir_all(dir).unwrap();
    let socket = dir.join(format!("{sid}.sock"));
    let _ = std::fs::remove_file(&socket);
    let discovery = serde_json::json!({
        "sid": sid, "pid": 1, "startedMs": 1, "access": "command", "socket": socket,
    });
    std::fs::write(dir.join(format!("{sid}.json")), discovery.to_string()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let hello = format!(
        "{}\n",
        serde_json::json!({
            "v": 1, "sid": sid, "seq": 0, "ts": 1, "path": ["main"], "type": "hello",
            "session": "s", "model": "p:m", "pid": 1, "access": "command",
        })
    );
    tokio::spawn(async move {
        let mut n = 0;
        while let Ok((mut stream, _)) = listener.accept().await {
            n += 1;
            let _ = stream.write_all(hello.as_bytes()).await;
            tokio::spawn(serve(n, stream));
        }
    })
}

/// [`fake_haest_serving`], each connection held 5 s and read never.
fn fake_haest(dir: &Path, sid: &str) -> tokio::task::JoinHandle<()> {
    fake_haest_serving(dir, sid, |_, stream| async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(stream);
    })
}

/// A reply frame to request `id`: done, or refused with `code`.
fn reply_line(id: &str, code: Option<&str>) -> String {
    let mut reply = serde_json::json!({
        "v": 1, "sid": "s", "seq": 0, "ts": 1, "path": ["main"], "type": "reply",
        "id": id, "ok": code.is_none(),
    });
    if let Some(code) = code {
        reply["error"] = "not read".into();
        reply["code"] = code.into();
    }
    format!("{reply}\n")
}

/// T57 B2: what the window asks of a haest goes on one connection in the
/// order asked, and a stop asked after a turn is neither held behind
/// the turn's reply nor sent ahead of it. The haest here answers the
/// stop at once, and the turn, which it reads first, once the stop
/// came: unread. Each request had a connection of its own, which a
/// stop could pass.
#[tokio::test]
async fn a_stop_after_a_turn_goes_after_it_on_one_connection_and_waits_for_nothing() {
    let scratch = Scratch::new("ord");
    let abs = scratch.0.clone();
    let (seen_tx, mut seen) = mpsc::unbounded_channel();
    let server = fake_haest_serving(&abs, "ord-1", move |n, stream| {
        let seen = seen_tx.clone();
        async move {
            let (read, mut write) = stream.into_split();
            let mut lines = tokio::io::BufReader::new(read).lines();
            let mut turn = None;
            while let Ok(Some(line)) = lines.next_line().await {
                let asked: Value = serde_json::from_str(&line).unwrap();
                let id = asked["id"].as_str().unwrap().to_owned();
                let kind = asked["type"].as_str().unwrap().to_owned();
                let _ = seen.send((n, kind.clone()));
                if kind == "turn" {
                    turn = Some(id);
                    continue;
                }
                let mut out = reply_line(&id, None);
                if let Some(turn) = turn.take() {
                    out.push_str(&reply_line(&turn, Some(haest::wire::UNREAD)));
                }
                write.write_all(out.as_bytes()).await.unwrap();
            }
        }
    });
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let sid = "ord-1".to_owned();
    let text = "typed".to_owned();
    let tag = Tag::Turn {
        sent: 1,
        text: text.clone(),
    };
    let request = Request::turn(text);
    link.send(Cmd::Send {
        sid: sid.clone(),
        request,
        tag,
    });
    let request = Request::Control(haest::wire::Control::Interrupt);
    link.send(Cmd::Send {
        sid,
        request,
        tag: Tag::Interrupt,
    });
    let mut replies = Vec::new();
    while replies.len() < 2 {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("both replies come")
            .expect("the link runs");
        if let Event::Reply { tag, result, .. } = event {
            replies.push((
                tag,
                result.map_err(|e| matches!(e, LinkError::Unread { .. })),
            ));
        }
    }
    server.abort();
    let mut asked = Vec::new();
    while let Ok(one) = seen.try_recv() {
        asked.push(one);
    }
    // Discovery connects too: the requests' connection is any one.
    let kinds: Vec<&str> = asked.iter().map(|(_, kind)| kind.as_str()).collect();
    assert_eq!(kinds, ["turn", "control"]);
    assert_eq!(asked[0].0, asked[1].0, "one connection: {asked:?}");
    let turn = Tag::Turn {
        sent: 1,
        text: "typed".into(),
    };
    assert_eq!(replies, [(Tag::Interrupt, Ok(None)), (turn, Err(true))]);
}

/// Round 2 UI N7: detaching from a haest closes the connection the
/// window's requests to it went on; it stayed open, with its task, for
/// as long as the window ran.
#[tokio::test]
async fn detaching_closes_the_requests_connection() {
    let scratch = Scratch::new("det");
    let abs = scratch.0.clone();
    let (seen_tx, mut seen) = mpsc::unbounded_channel();
    let server = fake_haest_serving(&abs, "det-1", move |n, stream| {
        let seen = seen_tx.clone();
        async move {
            let (read, mut write) = stream.into_split();
            let mut lines = tokio::io::BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let asked: Value = serde_json::from_str(&line).unwrap();
                let id = asked["id"].as_str().unwrap().to_owned();
                let _ = seen.send((n, "asked"));
                let _ = write.write_all(reply_line(&id, None).as_bytes()).await;
            }
            let _ = seen.send((n, "closed"));
        }
    });
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let sid = "det-1".to_owned();
    let request = Request::Control(haest::wire::Control::Interrupt);
    let tag = Tag::Interrupt;
    link.send(Cmd::Send {
        sid: sid.clone(),
        request,
        tag,
    });
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv()).await;
        if let Event::Reply { .. } = event.expect("the reply comes").expect("the link runs") {
            break;
        }
    }
    let asked_on = loop {
        match seen.recv().await {
            Some((n, "asked")) => break n,
            Some(_) => {}
            None => panic!("the server ended"),
        }
    };
    link.send(Cmd::Detach { sid });
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some((n, what)) = seen.recv().await {
            if (n, what) == (asked_on, "closed") {
                return true;
            }
        }
        false
    })
    .await;
    server.abort();
    assert_eq!(closed.ok(), Some(true), "the connection stayed open");
}

/// The replies to the requests the window sent, as many as `n`, each within
/// `within` of the last.
async fn replies(
    events: &async_channel::Receiver<Event>,
    n: usize,
    within: Duration,
) -> Vec<(Tag, Result<Option<Value>, LinkError>)> {
    let mut replies = Vec::new();
    while replies.len() < n {
        let event = tokio::time::timeout(within, events.recv())
            .await
            .unwrap_or_else(|_| panic!("reply {} of {n} never came", replies.len() + 1))
            .expect("the link runs");
        if let Event::Reply { tag, result, .. } = event {
            replies.push((tag, result));
        }
    }
    replies
}

/// A discovery file for `sid` in `dir` (absolute) naming a socket that
/// takes connections and never says `hello` (a suspended or wedged
/// haest), and the task holding them.
fn mute_haest(dir: &Path, sid: &str) -> tokio::task::JoinHandle<()> {
    std::fs::create_dir_all(dir).unwrap();
    let socket = dir.join(format!("{sid}.sock"));
    let discovery = serde_json::json!({
        "sid": sid, "pid": 1, "startedMs": 1, "access": "command", "socket": socket,
    });
    std::fs::write(dir.join(format!("{sid}.json")), discovery.to_string()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    })
}

/// A turn, as the window sends it.
fn turn(text: &str, sent: u64) -> (Request, Tag) {
    let text: String = text.into();
    (Request::turn(text.clone()), Tag::Turn { sent, text })
}

/// Round 3 UI N1, round 4 U2 and UI N4: a haest that takes the connection
/// and never says `hello`: once the wait for its connection runs out, the
/// turn and the stop queued behind it are both answered, together, "not
/// sent" (nothing was written), so the turn's text goes back to the
/// composer. The turn was refused as "no answer" and its text lost, and
/// each request behind it waited for a connect of its own (k x 10 s).
#[tokio::test]
async fn a_haest_that_never_says_hello_answers_every_request_queued_not_sent() {
    let scratch = Scratch::new("mute");
    let abs = scratch.0.clone();
    let server = mute_haest(&abs, "mute-1");
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let (request, tag) = turn("fix the build", 1);
    let sid = || "mute-1".to_owned();
    link.send(Cmd::Send {
        sid: sid(),
        request,
        tag,
    });
    let request = Request::Control(haest::wire::Control::Interrupt);
    let tag = Tag::Interrupt;
    link.send(Cmd::Send {
        sid: sid(),
        request,
        tag,
    });
    let (request, tag) = turn("and the tests", 2);
    link.send(Cmd::Send {
        sid: sid(),
        request,
        tag,
    });
    // One wait for the connection answers all three; one each would
    // take three.
    let begun = std::time::Instant::now();
    let got = replies(&events, 3, ANSWER_WAIT * 2).await;
    let took = begun.elapsed();
    server.abort();
    assert!(took < ANSWER_WAIT * 2, "{took:?}");
    assert!(matches!(&got[0].0, Tag::Turn { sent: 1, .. }), "{got:?}");
    assert_eq!(got[1].0, Tag::Interrupt);
    assert!(matches!(&got[2].0, Tag::Turn { sent: 2, .. }), "{got:?}");
    let why = |i: usize| match &got[i].1 {
        Err(LinkError::NotSent { source }) => Some(source),
        _ => None,
    };
    assert!(
        matches!(
            why(0),
            Some(Unsent::Connect {
                source: TransportError::HelloTimeout
            })
        ),
        "{got:?}"
    );
    assert!(matches!(why(1), Some(Unsent::Behind)), "{got:?}");
    assert!(matches!(why(2), Some(Unsent::Behind)), "{got:?}");
}

/// Round 4 U2: a turn whose haest's socket cannot be reached (it went
/// away) is answered "not sent", so its text goes back to the composer;
/// it was refused and the text lost.
#[tokio::test]
async fn a_turn_to_a_haest_that_cannot_be_reached_is_not_sent() {
    let scratch = Scratch::new("gone");
    let abs = scratch.0.clone();
    std::fs::create_dir_all(&abs).unwrap();
    let discovery = serde_json::json!({
        "sid": "gone-1", "pid": 1, "startedMs": 1, "access": "command",
        "socket": abs.join("gone-1.sock"),
    });
    std::fs::write(abs.join("gone-1.json"), discovery.to_string()).unwrap();
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let (request, tag) = turn("fix the build", 1);
    let sid = "gone-1".to_owned();
    link.send(Cmd::Send { sid, request, tag });
    let got = replies(&events, 1, ANSWER_WAIT * 2).await;
    assert!(
        matches!(
            &got[0].1,
            Err(LinkError::NotSent {
                source: Unsent::Connect { .. }
            })
        ),
        "{got:?}"
    );
}

/// Round 5 UI N1: a turn whose write fails (the haest exited while it was
/// written: EPIPE) never reached it, so it is answered "not sent" and its
/// text goes back to the composer. It was answered as the socket failing,
/// its text lost.
#[tokio::test]
async fn a_turn_whose_write_fails_is_not_sent() {
    let scratch = Scratch::new("epipe");
    let abs = scratch.0.clone();
    // It says hello, reads nothing, and exits while the turn, too big for
    // the socket's buffer, is still being written.
    let server = fake_haest_serving(&abs, "epipe-1", |_, stream| async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(stream);
    });
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let (request, tag) = turn(&"x".repeat(16 << 20), 1);
    let sid = "epipe-1".to_owned();
    link.send(Cmd::Send { sid, request, tag });
    let got = replies(&events, 1, ANSWER_WAIT * 2).await;
    server.abort();
    let result = &got[0].1;
    assert!(
        matches!(
            result,
            Err(LinkError::NotSent {
                source: Unsent::Write { .. }
            })
        ),
        "{result:?}"
    );
}

/// Round 6 N4: a turn written before another whose write fails (the haest
/// exited while it was written) may have reached the haest, so it is
/// answered as the connection ended, not left waiting for a reply that
/// will never come; the one whose write failed is "not sent".
#[tokio::test]
async fn a_turn_written_before_a_failed_write_is_answered_as_ended() {
    let scratch = Scratch::new("epipe2");
    let abs = scratch.0.clone();
    let server = fake_haest_serving(&abs, "epipe-2", |_, stream| async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(stream);
    });
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let sid = || "epipe-2".to_owned();
    let (request, tag) = turn("small", 1);
    link.send(Cmd::Send {
        sid: sid(),
        request,
        tag,
    });
    let (request, tag) = turn(&"x".repeat(16 << 20), 2);
    link.send(Cmd::Send {
        sid: sid(),
        request,
        tag,
    });
    let got = replies(&events, 2, ANSWER_WAIT * 2).await;
    server.abort();
    let of = |sent: u64| {
        let reply = got
            .iter()
            .find(|(t, _)| matches!(t, Tag::Turn { sent: s, .. } if *s == sent));
        reply.map(|(_, result)| result)
    };
    let written = of(1);
    assert!(
        matches!(
            written,
            Some(Err(LinkError::Transport {
                source: TransportError::Ended
            }))
        ),
        "{written:?}"
    );
    let failed = of(2);
    assert!(
        matches!(
            failed,
            Some(Err(LinkError::NotSent {
                source: Unsent::Write { .. }
            }))
        ),
        "{:?}",
        failed.map(|r| r.as_ref().err())
    );
}

/// Round 3 UI N1: a request that is not a turn and gets no reply is
/// answered so once [`ANSWER_WAIT`] ran out (`late`); the connection stays.
#[tokio::test]
async fn a_request_with_no_reply_is_answered_once_its_wait_ran_out() {
    let scratch = Scratch::new("late");
    let abs = scratch.0.clone();
    let server = fake_haest(&abs, "late-1");
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    let request = Request::Control(haest::wire::Control::Interrupt);
    let sid = "late-1".to_owned();
    link.send(Cmd::Send {
        sid,
        request,
        tag: Tag::Interrupt,
    });
    let got = replies(&events, 1, ANSWER_WAIT * 2).await;
    server.abort();
    assert!(
        matches!(&got[0].1, Err(LinkError::NoAnswer { .. })),
        "{got:?}"
    );
}

/// `abs` as a path relative to the working directory: `../..` up to the
/// root, then `abs` below it.
fn relative(abs: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap();
    let ups = cwd.components().count() - 1;
    let mut rel: PathBuf = std::iter::repeat_n("..", ups).collect();
    rel.push(abs.strip_prefix("/").unwrap());
    rel
}

/// A newer haest's history can hold a kind of message this haest does
/// not know: that one is left out, and the rest still catch the window
/// up. Each message failed the whole history before.
#[test]
fn a_history_message_this_haest_cannot_read_is_left_out_alone() {
    let said = |text: &str| serde_json::to_value(Message::user(text)).unwrap();
    let newer = serde_json::json!({"role": "verdict", "content": "a newer haest's"});
    let reply = serde_json::json!({"seq": 7, "messages": [said("one"), newer, said("two")]});
    let (seq, messages) = parse_history(&reply).expect("the history reads");
    assert_eq!(
        (seq, messages),
        (7, vec![Message::user("one"), Message::user("two")])
    );
}

/// Messages that are not a list at all are still refused.
#[test]
fn a_history_whose_messages_are_not_a_list_is_refused() {
    let reply = serde_json::json!({"seq": 7, "messages": {"role": "user"}});
    assert!(matches!(
        parse_history(&reply),
        Err(LinkError::HistoryMessages { .. })
    ));
}

// Found by the live test: a relative `--control-dir` found no
// haest, because haest kept a discovery file only when its socket path
// equalled `<dir>/<sid>.sock` as the reader spelled the dir. Fixed in
// haest-transport (running_sessions); this keeps haest-gui honest about it.
// The dir is under /tmp: a socket's path has to fit in 104 bytes.
#[tokio::test]
async fn a_relative_control_dir_finds_the_haests_in_it() {
    let scratch = Scratch::new("rel");
    let abs = scratch.0.clone();
    let dir = relative(&abs);
    let server = fake_haest(&abs, "rel-1");
    let (_link, events) = Link::start(&tokio::runtime::Handle::current(), dir.clone());
    let first = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("discovery answers")
        .expect("the link runs");
    server.abort();
    let Event::Sessions(found) = first else {
        panic!("the first event is the sessions found, not {first:?}");
    };
    assert_eq!(
        found.iter().map(|f| f.sid.as_str()).collect::<Vec<_>>(),
        ["rel-1"]
    );
}
