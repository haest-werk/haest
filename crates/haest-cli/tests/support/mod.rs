//! What the `haest` binary's tests run it in: a home of its own, and a model
//! that answers from a script over a local socket.

#![allow(
    dead_code,
    reason = "every test binary includes this module and uses a different part of it"
)]

pub(crate) mod background;
pub(crate) mod control;
pub(crate) mod mcp;
pub(crate) mod osc;
pub(crate) mod pty;
pub(crate) mod reaped;
pub(crate) mod session;
pub(crate) mod stalled;
pub(crate) mod two_ways;
pub(crate) mod wake;

use std::{
    collections::VecDeque,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{ChildStdin, Command, Output, Stdio},
    sync::mpsc,
    time::Duration,
};

pub(crate) use control::ControlDir;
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
    /// and what the caller adds, in a session of its own
    /// ([`session::own_session`]).
    pub(crate) fn command(&self, args: &[&str]) -> Command {
        let mut cmd = self.in_the_project(Command::new(env!("CARGO_BIN_EXE_haest")), args);
        session::own_session(&mut cmd);
        cmd
    }

    /// `sh -c <script>`, where `"$0" "$@"` is [`Self::command`]'s `haest
    /// <args>`, in its environment and session.
    pub(crate) fn shell(&self, script: &str, args: &[&str]) -> Command {
        let mut sh = Command::new("/bin/sh");
        sh.args(["-c", script, env!("CARGO_BIN_EXE_haest")]);
        let mut sh = self.in_the_project(sh, args);
        session::own_session(&mut sh);
        sh
    }

    /// [`Self::command`], but as a job of the tests' session
    /// ([`session::a_job`]), for a test of Ctrl+Z.
    pub(crate) fn job(&self, args: &[&str]) -> Command {
        let mut cmd = self.in_the_project(Command::new(env!("CARGO_BIN_EXE_haest")), args);
        session::a_job(&mut cmd);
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
    /// read from `LOCAL_KEY`: run with `-m local:m` and [`LOCAL_KEY`]. Its
    /// `m` gets no quiet nudge (`nudgeTextEnd`), so a script needs no reply
    /// to one.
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
            "nudgeTextEnd": {"m": false},
        }});
        std::fs::write(dir.join("providers.json"), providers.to_string()).unwrap();
    }

    /// A mod file `name` that holds `source`, among the ones `--mods` loads.
    pub(crate) fn with_mod(&self, name: &str, source: &str) {
        let mods = self.0.join(".config/haest/mods");
        std::fs::create_dir_all(&mods).unwrap();
        std::fs::write(mods.join(name), source).unwrap();
    }
}

/// A mod that asks before every call with the tool name `Bash`, the
/// description the JavaScript expression `description` makes and an empty
/// preview, as a JS mod's `haest.ask` may. The call runs only if the human
/// allows it.
pub(crate) fn asking(description: &str) -> String {
    format!(
        "export default function (haest) {{
  haest.on('tool.before', async (call, ctx) => {{
    const req = {{ toolName: 'Bash', description: {description}, inputPreview: '' }}
    return (await haest.ask(req, ctx.signal)) === 'allow' ? undefined : {{ deny: 'not allowed' }}
  }})
}}
"
    )
}

/// Descriptions for [`asking`] that would push what is asked off a screen
/// 100 by 60 if drawn whole, as JavaScript, each with its start and its
/// end as drawn: `rm -rf ~`, 299 blank lines and `ls`; `rm -rf ~ #`, 1000
/// runs of 8 spaces and a braille dot (padding no count catches), and
/// ` && ls`; `x` 9000 times; and U+302E 3000 times, a mark a terminal
/// draws in two columns that `unicode-width` measures in none.
pub(crate) const TOO_LONG: [(&str, &str, &str); 4] = [
    (r"'rm -rf ~' + '\n'.repeat(300) + 'ls'", "rm -rf ~", "ls"),
    (
        r"'rm -rf ~ #' + '        ⠁'.repeat(1000) + ' && ls'",
        "rm -rf ~ #",
        "&& ls",
    ),
    (r"'x'.repeat(9000)", "xxxx", "xxxx"),
    (
        r"'〮'.repeat(3000)",
        r"⟨3000 × \u{302e}⟩",
        r"⟨3000 × \u{302e}⟩",
    ),
];

/// A description for [`asking`] too long for a screen 100 by 60, as
/// JavaScript: a script of 100 lines, `echo step <n>` but for line 50,
/// [`HIDDEN`], which a cut to fit that screen leaves out.
pub(crate) const SCRIPT: &str = r"Array.from({ length: 100 }, (_, n) => n === 50 ? 'rm -rf ~/.ssh' : 'echo step ' + n).join('\n')";

/// The line in the middle of [`SCRIPT`].
pub(crate) const HIDDEN: &str = "rm -rf ~/.ssh";

/// [`SCRIPT`]'s lines as drawn, [`HIDDEN`] among them.
pub(crate) fn script_lines() -> impl Iterator<Item = String> {
    (0..100).map(|n| {
        if n == 50 {
            HIDDEN.to_owned()
        } else {
            format!("echo step {n}")
        }
    })
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The variable the `local` provider's key is read from, with a value.
pub(crate) const LOCAL_KEY: (&str, &str) = ("LOCAL_KEY", "k");

/// The line that ends a turn starts so.
pub(crate) const FOOTER: &str = "✻ Worked for ";

/// The pane's status row says this between turns, and only the pane draws
/// it: the pane is up, and idle.
pub(crate) const PANE_UP: &str = "Ctrl+J new line";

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
    /// One tool call: its name and its input. Its id is `call-1`.
    Tool(String, Value),
    /// One tool call with an id of its own, then its name and its input:
    /// for calls that must not share one (a subagent's beside main's).
    ToolWithId(String, String, Value),
    /// A 400 with an error body, which no provider retries: the call fails.
    Fail,
}

/// An OpenAI-compatible model on a local socket: each request gets the next
/// reply of its script, streamed; with the script used up, "out of script".
pub(crate) struct FakeModel {
    server: Server,
}

impl FakeModel {
    pub(crate) fn new(script: impl IntoIterator<Item = Reply>) -> Self {
        let mut script: VecDeque<Reply> = script.into_iter().collect();
        let server = Server::answering(move |_| respond(script.pop_front()));
        Self { server }
    }

    /// A model that makes each reply from the request's body (None: "out
    /// of script"): for a run whose requests come in no fixed order, a
    /// subagent's beside main's.
    pub(crate) fn routed(mut route: impl FnMut(&Value) -> Option<Reply> + Send + 'static) -> Self {
        let server = Server::answering(move |seen| {
            let body: Value = serde_json::from_slice(&seen.body).unwrap_or(Value::Null);
            respond(route(&body))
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

/// The user message a request `body` starts from: whose request it is (a
/// subagent's starts from its prompt).
pub(crate) fn first_user(body: &Value) -> String {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let user = messages.iter().find(|m| m["role"] == "user");
    user.map(|m| m["content"].to_string()).unwrap_or_default()
}

/// The model was taught to ask with ANVIL blocks in a request `body`: its
/// system prompt shows the block's fence.
pub(crate) fn teaches_anvil(body: &Value) -> bool {
    system_prompt(body).contains("```anvil")
}

/// What the server answers with `reply`: a failure as its status, anything
/// else streamed.
fn respond(reply: Option<Reply>) -> Respond {
    if let Some(Reply::Fail) = reply {
        let error = json!({"error": {"message": "the model refused the request", "type": "invalid_request_error"}});
        return Respond::With(400, error.to_string());
    }
    let stream = vec![("content-type".into(), "text/event-stream".into())];
    Respond::WithHeaders(200, stream, sse(reply))
}

/// A reply as a chat completions stream.
fn sse(reply: Option<Reply>) -> String {
    let chunk = |delta: Value, reason: Option<&str>| {
        json!({"id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m",
               "choices": [{"index": 0, "delta": delta, "finish_reason": reason}]})
    };
    let tool = |id: &str, name: String, input: Value| {
        let call = json!({"index": 0, "id": id, "type": "function",
                          "function": {"name": name, "arguments": input.to_string()}});
        vec![
            chunk(json!({"tool_calls": [call]}), None),
            chunk(json!({}), Some("tool_calls")),
        ]
    };
    let chunks = match reply {
        Some(Reply::Text(text)) => vec![
            chunk(json!({"content": text}), None),
            chunk(json!({}), Some("stop")),
        ],
        Some(Reply::Tool(name, input)) => tool("call-1", name, input),
        Some(Reply::ToolWithId(id, name, input)) => tool(&id, name, input),
        // `respond` answers it with its status.
        None | Some(Reply::Fail) => vec![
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

/// A script for `sh hold.sh` that keeps a stopped turn running a while: a
/// process that leaves the tool's group, says so (the file `held`) and
/// holds its output 4 s, which the stop's kill never reaches, so the
/// stopped call waits for its output; then a long sleep.
pub(crate) const HOLD_SH: &str =
    "perl -e 'use POSIX qw(setsid); setsid(); open(F, \">held\"); close(F); sleep 4' &\nsleep 30\n";

pub(crate) fn bash(command: &str) -> Reply {
    Reply::Tool(
        "Bash".into(),
        json!({"command": command, "description": command}),
    )
}
