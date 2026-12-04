//! What the `haest` binary's tests run it in: a home of its own, and a model
//! that answers from a script over a local socket.

#![allow(
    dead_code,
    reason = "every test binary includes this module and uses a different part of it"
)]

pub(crate) mod background;
pub(crate) mod mcp;
pub(crate) mod osc;
pub(crate) mod pty;
pub(crate) mod reaped;
pub(crate) mod stalled;

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{ChildStdin, Command, Output, Stdio},
    sync::mpsc,
    time::Duration,
};

use haest_http::testing::{Respond, Server};
use reaped::Reaped;
use serde_json::{Value, json};

/// A home of its own (haest's files and data under it) with a project dir in
/// it; gone at the end.
pub(crate) struct Home(pub PathBuf);

impl Home {
    pub(crate) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("haest-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("w")).unwrap();
        Home(dir)
    }

    /// `haest <args>` in the project, stdin empty, its environment only HOME
    /// and what the caller adds, in a session of its own ([`own_session`]).
    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut cmd = self.in_the_project(Command::new(env!("CARGO_BIN_EXE_haest")), args);
        own_session(&mut cmd);
        cmd
    }

    /// `sh -c <script>`, where `"$0" "$@"` is [`Self::command`]'s `haest
    /// <args>`, in its environment and session.
    pub(crate) fn shell(&self, script: &str, args: &[&str]) -> Command {
        let mut sh = Command::new("/bin/sh");
        sh.args(["-c", script, env!("CARGO_BIN_EXE_haest")]);
        let mut sh = self.in_the_project(sh, args);
        own_session(&mut sh);
        sh
    }

    /// [`Self::command`], but in a process group of its own in the tests'
    /// session, as a shell starts a job, for a test of Ctrl+Z: SIGTSTP stops
    /// only a group with a parent in its session (the group of a session of
    /// its own is orphaned, and ignores it). It lets go of the tests'
    /// controlling terminal all the same (TIOCNOTTY, which keeps it in the
    /// session), so `/dev/tty` is never that terminal: crossterm measures
    /// the pane on `/dev/tty` where it opens.
    #[expect(
        unsafe_code,
        reason = "open(2), TIOCNOTTY and close(2) between fork and exec"
    )]
    pub(crate) fn job(&self, args: &[&str]) -> Command {
        use std::os::unix::process::CommandExt;
        let mut cmd = self.in_the_project(Command::new(env!("CARGO_BIN_EXE_haest")), args);
        cmd.process_group(0);
        let let_go = || {
            // SAFETY: a NUL-terminated path; open(2) is async-signal-safe.
            let tty = unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) };
            if tty == -1 {
                return Ok(()); // The tests have no controlling terminal.
            }
            // SAFETY: ioctl(2) with no argument on a descriptor just
            // opened, then close(2) of it; both async-signal-safe.
            let let_go = unsafe { libc::ioctl(tty, libc::TIOCNOTTY) };
            let error = std::io::Error::last_os_error();
            // SAFETY: as above.
            unsafe { libc::close(tty) };
            if let_go == -1 { Err(error) } else { Ok(()) }
        };
        // SAFETY: `let_go` makes only async-signal-safe calls, between fork
        // and exec, and touches no memory of the parent's.
        unsafe { cmd.pre_exec(let_go) };
        cmd
    }

    fn in_the_project(&self, mut cmd: Command, args: &[&str]) -> Command {
        cmd.arg("-C")
            .arg(self.0.join("w"))
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .stdin(Stdio::null());
        cmd
    }

    /// [`Self::command`] with `vars`, run to its end.
    pub(crate) fn haest(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let mut cmd = self.command(args);
        cmd.envs(vars.iter().copied()).output().unwrap()
    }

    /// The session files haest saved (`<id>.jsonl`; a session's lock file
    /// beside it is not one).
    pub(crate) fn sessions(&self) -> Vec<PathBuf> {
        match std::fs::read_dir(self.0.join(".local/share/haest/sessions")) {
            Ok(dir) => dir
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// The provider `local` (an OpenAI-compatible server at `model`), its key
    /// read from `LOCAL_KEY`: run with `-m local:m` and [`LOCAL_KEY`].
    pub(crate) fn serve(&self, model: &FakeModel) {
        self.serve_at(&model.url());
    }

    /// [`Self::serve`] with the model at `url`.
    pub(crate) fn serve_at(&self, url: &str) {
        let dir = self.0.join(".config/haest");
        std::fs::create_dir_all(&dir).unwrap();
        let providers = json!({"local": {
            "type": "openai",
            "baseURL": format!("{url}/v1"),
            "apiKeyEnv": "LOCAL_KEY",
        }});
        std::fs::write(dir.join("providers.json"), providers.to_string()).unwrap();
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `cmd` starts in a session of its own, with no controlling terminal: the
/// terminal the tests run in (`/dev/tty`) is never haest's, whose modes and
/// questions (the background it asks, OSC 11) would reach it. A test's own
/// terminal is its controlling one only through [`pty::in_the_foreground`].
#[expect(unsafe_code, reason = "setsid(2) between fork and exec")]
pub(crate) fn own_session(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    let leave = || {
        // SAFETY: setsid(2) takes nothing and is async-signal-safe.
        if unsafe { libc::setsid() } == -1 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    };
    // SAFETY: `leave` makes only async-signal-safe calls, between fork and
    // exec, and touches no memory of the parent's.
    unsafe { cmd.pre_exec(leave) };
}

/// A control dir short enough for a socket path (a temp dir's own path can
/// be most of the 104 bytes one may have); gone at the end.
pub(crate) struct ControlDir(pub PathBuf);

impl ControlDir {
    pub(crate) fn new(name: &str) -> Self {
        let dir = PathBuf::from(format!("/tmp/hc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    pub(crate) fn flag(&self) -> String {
        format!("--control-dir={}", self.0.display())
    }

    /// The one session's id, once its discovery file is there.
    pub(crate) fn sid(&self) -> String {
        for _ in 0..500 {
            let found = std::fs::read_dir(&self.0).ok().and_then(|entries| {
                entries
                    .filter_map(|e| e.ok()?.path().file_name()?.to_str().map(String::from))
                    .find_map(|n| n.strip_suffix(".json").map(String::from))
            });
            if let Some(sid) = found {
                return sid;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no discovery file in {}", self.0.display());
    }

    pub(crate) fn is_empty(&self) -> bool {
        std::fs::read_dir(&self.0).map_or(true, |mut d| d.next().is_none())
    }
}

impl Drop for ControlDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The variable the `local` provider's key is read from, with a value.
pub(crate) const LOCAL_KEY: (&str, &str) = ("LOCAL_KEY", "k");

pub(crate) fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub(crate) fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `haest ctl <args>` in `home`, against the sockets in `dir`, run to its
/// end.
pub(crate) fn ctl(home: &Home, dir: &ControlDir, args: &[&str]) -> Output {
    let flag = dir.flag();
    home.haest(&[&["ctl"], args, &[flag.as_str()]].concat(), &[])
}

/// One answer of the [`FakeModel`].
#[derive(Debug, Clone)]
pub(crate) enum Reply {
    /// Text, then the end of the answer.
    Text(String),
    /// One tool call: its name and its input.
    Tool(String, Value),
}

/// An OpenAI-compatible model on a local socket: each request gets the next
/// reply of its script, streamed; with the script used up, "out of script".
pub(crate) struct FakeModel {
    server: Server,
}

impl FakeModel {
    pub(crate) fn new(script: impl IntoIterator<Item = Reply>) -> Self {
        let mut script: VecDeque<Reply> = script.into_iter().collect();
        let server = Server::answering(move |_| {
            let stream = vec![("content-type".into(), "text/event-stream".into())];
            Respond::WithHeaders(200, stream, sse(script.pop_front()))
        });
        Self { server }
    }

    /// A model that makes each reply from the request's body (None: "out
    /// of script"): for a run whose requests come in no fixed order, a
    /// subagent's beside main's.
    pub(crate) fn routed(mut route: impl FnMut(&Value) -> Option<Reply> + Send + 'static) -> Self {
        let server = Server::answering(move |seen| {
            let body: Value = serde_json::from_slice(&seen.body).unwrap_or(Value::Null);
            let stream = vec![("content-type".into(), "text/event-stream".into())];
            Respond::WithHeaders(200, stream, sse(route(&body)))
        });
        Self { server }
    }

    /// Its base URL.
    pub(crate) fn url(&self) -> String {
        self.server.url("")
    }

    /// The bodies of the requests so far.
    pub(crate) fn requests(&self) -> Vec<Value> {
        let seen = self.server.seen();
        let bodies = seen.iter().map(|s| serde_json::from_slice(&s.body));
        bodies.map(|body| body.unwrap_or(Value::Null)).collect()
    }
}

/// The system prompt a request `body` sent: its `system` messages' text.
pub(crate) fn system_prompt(body: &Value) -> String {
    let messages = body["messages"].as_array().into_iter().flatten();
    let system = messages.filter(|m| m["role"] == "system");
    system
        .map(|m| match &m["content"] {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
            other => other.to_string(),
        })
        .collect()
}

/// The model was taught to ask with ANVIL blocks in a request `body`: its
/// system prompt shows the block's fence.
pub(crate) fn teaches_anvil(body: &Value) -> bool {
    system_prompt(body).contains("```anvil")
}

/// A reply as a chat completions stream.
fn sse(reply: Option<Reply>) -> String {
    let chunk = |delta: Value, reason: Option<&str>| {
        json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
               "choices": [{"index": 0, "delta": delta, "finish_reason": reason}]})
    };
    let chunks = match reply {
        Some(Reply::Text(text)) => vec![
            chunk(json!({"content": text}), None),
            chunk(json!({}), Some("stop")),
        ],
        Some(Reply::Tool(name, input)) => {
            let call = json!({"index": 0, "id": "call-1", "type": "function",
                              "function": {"name": name, "arguments": input.to_string()}});
            vec![
                chunk(json!({"tool_calls": [call]}), None),
                chunk(json!({}), Some("tool_calls")),
            ]
        }
        None => vec![
            chunk(json!({"content": "out of script"}), None),
            chunk(json!({}), Some("stop")),
        ],
    };
    let usage = json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
                       "choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 2}});
    let mut body: String = chunks
        .iter()
        .chain([&usage])
        .map(|c| format!("data: {c}\n\n"))
        .collect();
    body.push_str("data: [DONE]\n\n");
    body
}

/// A running `haest --stdio`, from the parent's side; killed and reaped
/// when dropped.
pub(crate) struct Parent {
    pub child: Reaped,
    stdin: Option<ChildStdin>,
    frames: mpsc::Receiver<Value>,
}

impl Parent {
    pub(crate) fn start(home: &Home, args: &[&str]) -> Self {
        Self::start_with(home, args, &[])
    }

    /// [`Self::start`] with `vars` in its environment too.
    pub(crate) fn start_with(home: &Home, args: &[&str], vars: &[(&str, &str)]) -> Self {
        let mut cmd = home.command(&[&["--stdio", "-m", "local:m"], args].concat());
        let mut child = Reaped(
            cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
                .envs(vars.iter().copied())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let stdout = child.stdout.take().unwrap();
        let (tx, frames) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.unwrap();
                let frame = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
                if tx.send(frame).is_err() {
                    return;
                }
            }
        });
        Self {
            stdin: child.stdin.take(),
            child,
            frames,
        }
    }

    pub(crate) fn send(&mut self, request: Value) {
        let stdin = self.stdin.as_mut().expect("stdin is open");
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
    }

    pub(crate) fn turn(&mut self, id: &str, text: &str) {
        self.send(json!({"v": 1, "id": id, "type": "turn", "text": text}));
    }

    pub(crate) fn control(&mut self, id: &str, verb: &str) {
        self.send(json!({"v": 1, "id": id, "type": "control", "verb": verb}));
    }

    pub(crate) fn answer(&mut self, id: &str, ask: &Value, answer: &str) {
        self.send(
            json!({"v": 1, "id": id, "type": "approval_answer", "ask": ask, "answer": answer}),
        );
    }

    /// Frames up to and including the first `stop` matches.
    pub(crate) fn until(&self, stop: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let frame = match self.frames.recv_timeout(Duration::from_secs(20)) {
                Ok(frame) => frame,
                Err(e) => panic!("{e} waiting; seen: {seen:#?}"),
            };
            let done = stop(&frame);
            seen.push(frame);
            if done {
                return seen;
            }
        }
    }

    /// Frames up to the reply to `id`, which is the last.
    pub(crate) fn reply(&self, id: &str) -> Vec<Value> {
        self.until(|f| ty(f) == "reply" && f["id"] == id)
    }

    /// The next approval ask.
    pub(crate) fn ask(&self) -> Value {
        self.until(|f| ty(f) == "approval_ask").pop().unwrap()
    }

    /// Close stdin: the parent has nothing more to ask.
    pub(crate) fn close_stdin(&mut self) {
        drop(self.stdin.take());
    }

    /// Every frame still to come, until haest closes its stdout.
    pub(crate) fn rest(&self) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            match self.frames.recv_timeout(Duration::from_secs(20)) {
                Ok(frame) => seen.push(frame),
                Err(mpsc::RecvTimeoutError::Disconnected) => return seen,
                Err(e) => panic!("{e} waiting for stdout to close; seen: {seen:#?}"),
            }
        }
    }

    /// Close stdin and wait for the exit: its code and stderr.
    pub(crate) fn finish(mut self) -> (Option<i32>, String) {
        drop(self.stdin.take());
        let out = self.child.wait_with_output().unwrap();
        (out.status.code(), stderr(&out))
    }
}

pub(crate) fn ty(frame: &Value) -> &str {
    frame["type"].as_str().unwrap_or_default()
}

pub(crate) fn bash(command: &str) -> Reply {
    Reply::Tool(
        "Bash".into(),
        json!({"command": command, "description": command}),
    )
}
