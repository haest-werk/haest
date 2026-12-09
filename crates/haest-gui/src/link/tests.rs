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

/// Round 3 UI N1: a haest whose socket takes the connection and never says
/// `hello` (suspended, wedged) gets each request answered once the wait
/// for its connection ran out, a stop and what follows it included; the
/// connect was awaited with no deadline and held every request to it.
#[tokio::test]
async fn a_haest_that_never_says_hello_answers_each_request_in_time() {
    let scratch = Scratch::new("mute");
    let abs = scratch.0.clone();
    std::fs::create_dir_all(&abs).unwrap();
    let socket = abs.join("mute-1.sock");
    let discovery = serde_json::json!({
        "sid": "mute-1", "pid": 1, "startedMs": 1, "access": "command", "socket": socket,
    });
    std::fs::write(abs.join("mute-1.json"), discovery.to_string()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let (link, events) = Link::start(&tokio::runtime::Handle::current(), abs.clone());
    for tag in [Tag::Interrupt, Tag::Interrupt] {
        let request = Request::Control(haest::wire::Control::Interrupt);
        let sid = "mute-1".to_owned();
        link.send(Cmd::Send { sid, request, tag });
    }
    let got = replies(&events, 2, ANSWER_WAIT * 2).await;
    server.abort();
    for (tag, result) in got {
        assert_eq!(tag, Tag::Interrupt);
        assert!(
            matches!(result, Err(LinkError::NoAnswer { .. })),
            "{result:?}"
        );
    }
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
