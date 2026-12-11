//! A control socket answering `haest attach` on the test's say-so:
//! hello at once, the snapshot and events replies when their gate
//! opens, anything else (inventory, a typed turn) at once, a reply
//! held at its gate holding up none of the requests after it. Its
//! history is one finished exchange. Holds the first frame back as
//! long as a test needs, with no timing guesswork. And a socket that
//! accepts and never says hello ([`Stub::mute`]).

use std::{
    io::{BufRead, BufReader, Write},
    os::fd::OwnedFd,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::ControlDir;

pub(crate) struct Stub {
    pub(crate) sid: String,
    gates: Arc<(Mutex<Gates>, Condvar)>,
    seen: Arc<Mutex<Vec<String>>>,
}

#[derive(Default)]
struct Gates {
    snapshot: bool,
    events: bool,
}

impl Stub {
    pub(crate) fn start(dir: &ControlDir, sid: &str) -> Self {
        let listener = Self::listen(dir, sid);
        let gates = Arc::new((Mutex::new(Gates::default()), Condvar::new()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let served = gates.clone();
        let heard = seen.clone();
        let named = sid.to_string();
        std::thread::spawn(move || serve(listener, &named, &served, &heard));
        Self {
            sid: sid.to_string(),
            gates,
            seen,
        }
    }

    /// A session's socket in `dir` that accepts every connection and
    /// never says hello: a wedged session, for as long as the test runs.
    pub(crate) fn mute(dir: &ControlDir, sid: &str) -> Self {
        let listener = Self::listen(dir, sid);
        std::thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok((stream, _)) = listener.accept() {
                held.push(stream);
            }
        });
        Self {
            sid: sid.to_string(),
            gates: Arc::default(),
            seen: Arc::default(),
        }
    }

    /// `sid`'s discovery file and its socket, bound, in `dir`.
    fn listen(dir: &ControlDir, sid: &str) -> std::os::unix::net::UnixListener {
        std::fs::create_dir_all(&dir.0).unwrap();
        let socket = dir.0.join(format!("{sid}.sock"));
        std::fs::write(
            dir.0.join(format!("{sid}.json")),
            json!({
                "sid": sid,
                "pid": std::process::id(),
                "startedMs": 0,
                "access": "command",
                "socket": socket,
                "detached": true,
            })
            .to_string(),
        )
        .unwrap();
        std::os::unix::net::UnixListener::bind(&socket).unwrap()
    }

    pub(crate) fn open_snapshot(&self) {
        self.open(|gates| gates.snapshot = true);
    }

    pub(crate) fn open_events(&self) {
        self.open(|gates| gates.events = true);
    }

    fn open(&self, f: impl FnOnce(&mut Gates)) {
        let (lock, cvar) = &*self.gates;
        f(&mut lock.lock().unwrap());
        cvar.notify_all();
    }

    /// The `type` of every request line come in, in order.
    pub(crate) fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// Waits up to `within` for a request of type `ty` to come in.
    pub(crate) fn saw(&self, ty: &str, within: Duration) -> bool {
        let until = Instant::now() + within;
        while !self.seen().iter().any(|t| t == ty) {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

/// One connection of `sid`'s socket until it closes.
fn serve(
    listener: std::os::unix::net::UnixListener,
    sid: &str,
    gates: &Arc<(Mutex<Gates>, Condvar)>,
    seen: &Arc<Mutex<Vec<String>>>,
) {
    let Ok((stream, _)) = listener.accept() else {
        return;
    };
    let Ok(writer) = stream.try_clone() else {
        return;
    };
    let writer = Arc::new(Mutex::new(writer));
    let mut reader = BufReader::new(stream);
    let hello = json!({
        "type": "hello",
        "session": "stub-session",
        "model": "local:m",
        "pid": std::process::id(),
        "access": "command",
    });
    send(&writer, &envelope(sid, hello));
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let ty = request["type"].as_str().unwrap_or_default().to_string();
        seen.lock().unwrap().push(ty.clone());
        let id = request["id"].as_str().unwrap_or_default().to_string();
        let (gates, writer, sid) = (gates.clone(), writer.clone(), sid.to_string());
        let reply = move |result: Value| {
            let reply = json!({"type": "reply", "id": id, "ok": true, "result": result});
            send(&writer, &envelope(&sid, reply));
        };
        match ty.as_str() {
            "snapshot" => drop(std::thread::spawn(move || {
                wait(&gates, |gates| gates.snapshot);
                reply(json!({
                    "state": "idle",
                    "session": "stub-session",
                    "model": "local:m",
                    "queued": 0,
                    "messages": 2,
                    "lastSeq": 0,
                }));
            })),
            "events" => drop(std::thread::spawn(move || {
                wait(&gates, |gates| gates.events);
                reply(Value::Null);
            })),
            "history" => reply(history()),
            _ => reply(Value::Null),
        }
    }
}

/// The stub's history: one finished exchange.
fn history() -> Value {
    json!({
        "seq": 0,
        "messages": [
            {"role": "user", "content": "question one"},
            {
                "role": "assistant",
                "content": [{"type": "text", "text": "the earlier answer"}],
                "provider": "local",
                "model": "m",
                "usage": {
                    "input": 0, "output": 0, "reasoning": 0,
                    "cacheRead": 0, "cacheWrite": 0,
                    "cache_read": 0, "cache_write": 0,
                },
                "stopReason": "end_turn",
            },
        ],
    })
}

/// Until `open` of `gates` holds.
fn wait(gates: &Arc<(Mutex<Gates>, Condvar)>, open: impl Fn(&Gates) -> bool) {
    let (lock, cvar) = &**gates;
    let mut state = lock.lock().unwrap();
    while !open(&state) {
        state = cvar.wait(state).unwrap();
    }
}

/// One envelope line for `sid`, its body `extra` flattened in.
fn envelope(sid: &str, extra: Value) -> Value {
    let mut frame = json!({"v": 1, "sid": sid, "seq": 0, "ts": 0, "path": ["main"]});
    frame
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    frame
}

/// `frame` as one line on `writer`, whole.
fn send(writer: &Mutex<std::os::unix::net::UnixStream>, frame: &Value) {
    let _ = writeln!(writer.lock().unwrap(), "{frame}");
}

/// Whether `end`'s ECHO bit is on, as its modes stand.
#[expect(
    unsafe_code,
    reason = "tcgetattr(3) reads the pty slave's modes back off its own descriptor"
)]
pub(crate) fn echo(end: &OwnedFd) -> bool {
    use std::os::fd::AsRawFd;

    // SAFETY: `termios` is plain data, zeroed before `tcgetattr` fills it.
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `modes` is a valid out-pointer for the call.
    let got = unsafe { libc::tcgetattr(end.as_raw_fd(), &raw mut modes) };
    assert_eq!(got, 0);
    modes.c_lflag & libc::ECHO != 0
}

/// Waits until `end` stops echoing, up to 5 s.
pub(crate) fn echo_held_off(end: &OwnedFd) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if !echo(end) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
