//! Background sessions in tests: start one with `haest --bg`, reach it as a
//! peer on its socket, and never leave one behind (it runs in a session of
//! its own, so nothing else would end it when a test fails).

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    process::{Output, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{
    ControlDir, Home, LOCAL_KEY,
    reaped::{Found, Reaped, kill_tree},
    stderr, ty,
};

/// How long `haest --bg` may take to start the session and return.
const STARTS: Duration = Duration::from_secs(30);

/// A background session, stopped (SIGKILL, the tools it runs too) when
/// dropped if it still runs; what that cannot reach is in `reaped.rs`. Its
/// pid is no child of the test's, so nothing holds it: once the session
/// ends, the system may give it to another process. It is known by the
/// parent and start time `ps` gave it as it was found, and gets a signal
/// only while those still hold.
pub(crate) struct Background {
    /// Its stream id, whole.
    pub sid: String,
    /// None when it had ended already as it was found.
    process: Option<Found>,
}

impl Background {
    /// `haest --bg <args>` in `home` with its socket in `dir`, the model
    /// `local:m` and the real workspace: the started session, and what
    /// `--bg` printed.
    pub(crate) fn start(home: &Home, dir: &ControlDir, args: &[&str]) -> (Self, Output) {
        Self::start_in(home, dir, "real", args)
    }

    /// [`Background::start`] in the workspace `workspace` (`--workspace`).
    /// `--bg` gets [`STARTS`] to print the id and return.
    pub(crate) fn start_in(
        home: &Home,
        dir: &ControlDir,
        workspace: &str,
        args: &[&str],
    ) -> (Self, Output) {
        let flag = dir.flag();
        let base = [
            "--bg",
            "-m",
            "local:m",
            "--workspace",
            workspace,
            flag.as_str(),
        ];
        let mut cmd = home.command(&[&base[..], args].concat());
        cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut bg = Reaped(cmd.spawn().unwrap());
        assert!(bg.exits(STARTS), "--bg still runs after {STARTS:?}");
        let out = bg.wait_with_output().unwrap();
        assert!(out.status.success(), "--bg failed: {}", stderr(&out));
        let printed = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert_eq!(printed.len(), 8, "--bg prints the short id: {printed:?}");
        (Self::found(dir, &printed), out)
    }

    /// The background session in `dir` whose id starts with `id`.
    pub(crate) fn found(dir: &ControlDir, id: &str) -> Self {
        let sid = dir.sid();
        assert!(sid.starts_with(id), "{sid} is not {id}");
        let file = dir.0.join(format!("{sid}.json"));
        let discovery: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(discovery["detached"], true, "{discovery}");
        let pid = discovery["pid"].as_i64().unwrap() as i32;
        let process = Found::read(pid);
        Self { sid, process }
    }

    /// The short id, as `--bg` prints it.
    pub(crate) fn id(&self) -> &str {
        &self.sid[..8]
    }

    /// Its process's pid, as its discovery file said; None when it had
    /// ended already as it was found.
    pub(crate) fn pid(&self) -> Option<i32> {
        self.process.as_ref().map(|found| found.pid)
    }

    /// Whether its process still runs.
    pub(crate) fn runs(&self) -> bool {
        self.process.as_ref().is_some_and(Found::runs)
    }

    /// Waits up to 20 s for its process to end: true when it has.
    pub(crate) fn ends(&self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if !self.runs() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        if let Some(process) = self.process.take() {
            kill_tree(process);
        }
    }
}

/// A program on the session's socket, as `haest ctl` and `haest attach`
/// are: requests out, frames in.
pub(crate) struct Peer {
    stream: UnixStream,
    lines: BufReader<UnixStream>,
    next: u64,
}

impl Peer {
    /// Connected to session `sid` in `dir`, its `hello` read.
    pub(crate) fn connect(dir: &ControlDir, sid: &str) -> Self {
        let stream = UnixStream::connect(dir.0.join(format!("{sid}.sock"))).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let lines = BufReader::new(stream.try_clone().unwrap());
        let mut peer = Self {
            stream,
            lines,
            next: 0,
        };
        let hello = peer.frame().expect("a hello");
        assert_eq!(ty(&hello), "hello", "{hello}");
        peer
    }

    /// Send `request` (its `type` and fields) with an id of its own; that id.
    pub(crate) fn send(&mut self, mut request: Value) -> String {
        self.next += 1;
        let id = format!("r{}", self.next);
        request["v"] = json!(1);
        request["id"] = json!(id);
        writeln!(self.stream, "{request}").unwrap();
        id
    }

    /// The next frame; None once the connection ended.
    pub(crate) fn frame(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.lines.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap()),
        }
    }

    /// Frames up to and including the first `stop` matches.
    pub(crate) fn until(&mut self, stop: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let Some(frame) = self.frame() else {
                panic!("the connection ended first; seen: {seen:#?}");
            };
            let done = stop(&frame);
            seen.push(frame);
            if done {
                return seen;
            }
        }
    }

    /// The reply to request `id`, every frame before it skipped.
    pub(crate) fn reply(&mut self, id: &str) -> Value {
        self.until(|f| ty(f) == "reply" && f["id"] == id)
            .pop()
            .unwrap()
    }
}

/// Whether `frames` hold an answer of the model's with this text.
pub(crate) fn answered(frames: &[Value], text: &str) -> bool {
    frames
        .iter()
        .any(|f| ty(f) == "assistant" && f["message"]["content"][0]["text"] == text)
}
