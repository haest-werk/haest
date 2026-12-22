//! `uses: session`: a haest session, started when a rule needs one, does
//! what the rule's prompt says, and is ended again.
//!
//! It is a background session like any (`haest --bg`), so its human can
//! `haest attach` to it, and answers its approvals there. A `name` keeps one
//! conversation over many runs: the session is resumed each time, and joined
//! where it runs already.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use haest::{
    LoopEvent,
    automations::{StepEnd, StepKind, StepRun},
    core::{StopReason, error::report, session::sessions_dir},
    session::Body,
    transport::{UnixPeer, connect_session, reply_result},
    wire::{Access, Control, Origin, Outbound, Request, Snapshot},
};
use serde_json::{Map, Value, json};
use tokio::{process::Command, sync::mpsc};
use tokio_util::sync::CancellationToken;

use super::{
    notify::{say, show},
    rules::{Places, read, write},
};
use crate::{daemon::already_running, short};

pub(super) const KIND: &str = "session";

/// The most of what the rule read that goes along, in characters.
const MAX_DATA: usize = 20_000;

/// How long a session has to answer what takes no turn, and to end.
const SOON: Duration = Duration::from_secs(30);

pub(super) fn kind() -> StepKind {
    (StepKind::new().needs_written("prompt"))
        // What was read may pick one: a session for each pull request.
        .takes("name")
        .takes("model")
        .takes_written("profile")
        .takes_written("working-directory")
        .spends()
        .costs()
}

/// The sessions the rules start.
pub(super) struct Sessions {
    at: Arc<Places>,
    /// A named one does one step at a time.
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Which session a name stands for, on disk: one change at a time.
    names: Mutex<()>,
    /// Held by every step at work, so the supervisor's end can wait for them.
    working: Mutex<Option<mpsc::Sender<()>>>,
    done: tokio::sync::Mutex<mpsc::Receiver<()>>,
}

/// One step, on a task of its own: cut off, it still ends its session.
struct Work {
    this: Arc<Places>,
    step: StepRun,
    name: Option<String>,
    known: Option<String>,
    stop: CancellationToken,
}

/// How a step went: what it gave, or why it failed and what it gave before.
type Did = Result<Map<String, Value>, (String, Map<String, Value>)>;

impl Sessions {
    pub(super) fn new(at: Arc<Places>) -> Self {
        let (working, done) = mpsc::channel(1);
        Self {
            at,
            turns: Mutex::default(),
            names: Mutex::default(),
            working: Mutex::new(Some(working)),
            done: tokio::sync::Mutex::new(done),
        }
    }

    pub(super) async fn step(&self, step: StepRun) -> StepEnd {
        let stop = CancellationToken::new();
        let _stops_with_this = stop.clone().drop_guard();
        let name = step.with.get("name").map(plain).filter(|n| !n.is_empty());
        let turn = name.clone().map(|name| {
            let mut turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
            turns.entry(name).or_default().clone()
        });
        let turn = match turn {
            Some(turn) => Some(turn.lock_owned().await),
            None => None,
        };
        let Some(working) = (self.working.lock())
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return StepEnd::failed("haest automations stops", Map::new());
        };
        let known = name.as_ref().and_then(|name| self.names().remove(name));
        let work = Work {
            this: self.at.clone(),
            step,
            name,
            known,
            stop,
        };
        let (name_is, mut named) = mpsc::unbounded_channel();
        let work = tokio::spawn(async move {
            let _held = (working, turn);
            work.run(&name_is).await
        });
        // Kept as soon as it is known: a crash finds it again.
        while let Some((name, id)) = named.recv().await {
            self.remember(name, id);
        }
        match work.await {
            Ok(Ok(outputs)) => StepEnd::ok(outputs),
            Ok(Err((why, outputs))) => StepEnd::failed(why, outputs),
            Err(error) => StepEnd::failed(format!("it broke: {error}"), Map::new()),
        }
    }

    /// Every step cut off has ended its session.
    pub(super) async fn ended(&self) {
        drop((self.working.lock().unwrap_or_else(PoisonError::into_inner)).take());
        while self.done.lock().await.recv().await.is_some() {}
    }

    fn file(&self) -> PathBuf {
        self.at.kept.join("sessions.json")
    }

    fn names(&self) -> BTreeMap<String, String> {
        let text = read(&self.file()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn remember(&self, name: String, id: String) {
        let _one = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let mut names = self.names();
        if names.insert(name, id.clone()).as_ref() == Some(&id) {
            return;
        }
        let text = serde_json::to_string_pretty(&names).unwrap_or_default();
        if let Err(error) = write(&self.file(), &text) {
            say(&format!("which session is whose is not kept: {error}"));
        }
    }
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn failed(why: impl Into<String>) -> (String, Map<String, Value>) {
    (why.into(), Map::new())
}

impl Work {
    async fn run(self, name_is: &mpsc::UnboundedSender<(String, String)>) -> Did {
        let running = match &self.known {
            Some(id) => already_running(&self.this.control, id).await,
            None => None,
        };
        let (sid, ours) = match running {
            Some(sid) => (sid, false),
            None => (self.start().await.map_err(failed)?, true),
        };
        let peer = connect_session(&self.this.control, &sid).await;
        let mut peer = peer.map_err(|e| failed(report(&e)))?;
        let mut asked = false;
        let did = self.turn(&mut peer, name_is, &mut asked).await;
        // Whoever answered an approval may be in it still.
        if ours && !asked {
            let _ = tokio::time::timeout(SOON, close(peer)).await;
        }
        did
    }

    /// Start the session, a named one where it left off: its stream's id.
    async fn start(&self) -> Result<String, String> {
        let word = |name: &str| self.step.with.get(name).map(plain);
        let dir = self.this.home.join(home_path(
            &word("working-directory").unwrap_or_default(),
            &self.this.home,
        ));
        let mut haest = Command::new(program()?);
        haest.arg("--bg").arg("-C").arg(&dir);
        for (flag, value) in [
            ("--config-dir", &self.this.config_dir),
            ("--data-dir", &self.this.data_dir),
            ("--control-dir", &self.this.control),
        ] {
            let mut flag = std::ffi::OsString::from(format!("{flag}="));
            flag.push(value);
            haest.arg(flag);
        }
        // The rule's own caps hold its turns back; nobody types in between.
        haest.arg("--max-agent-turns=0");
        for (flag, value) in [("--model", word("model")), ("--profile", word("profile"))] {
            if let Some(value) = value {
                haest.arg(format!("{flag}={value}"));
            }
        }
        // A session somebody deleted since is a new one.
        let file = |id: &str| sessions_dir(&self.this.data_dir).join(format!("{id}.jsonl"));
        if let Some(id) = self.known.as_ref().filter(|id| file(id).exists()) {
            haest.arg(format!("--resume={id}"));
        }
        let out = (haest.stdin(Stdio::null()).output().await)
            .map_err(|e| format!("haest did not start: {e}"))?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
        if !out.status.success() {
            return Err(format!("the session did not start: {}", text(&out.stderr)));
        }
        Ok(text(&out.stdout))
    }

    /// The rule's prompt as a turn, to its end.
    async fn turn(
        &self,
        peer: &mut UnixPeer,
        name_is: &mpsc::UnboundedSender<(String, String)>,
        asked: &mut bool,
    ) -> Did {
        if peer.access() != Access::Command {
            return Err(failed("the session may only be watched"));
        }
        let before = now(peer).await.map_err(failed)?;
        if let Some(name) = &self.name {
            let _ = name_is.send((name.clone(), before.session.clone()));
        }
        // Only what comes from here on.
        let events = Request::Events {
            after: u64::MAX,
            follow: true,
        };
        let refused = |e: haest::transport::TransportError| failed(report(&e));
        soon(peer.call(events, |_| {})).await.map_err(failed)?;
        if self.stop.is_cancelled() {
            return Err(failed("it was stopped"));
        }
        let turn = Request::Turn {
            text: self.prompt(),
            origin: Some(Origin::Agent),
        };
        let id = peer.send(turn).await.map_err(refused)?;
        let (mut text, mut stopped) = (String::new(), false);
        let end = loop {
            let frame = tokio::select! {
                frame = peer.recv() => frame,
                () = self.stop.cancelled(), if !stopped => {
                    stopped = true;
                    let stop = Request::Control(Control::Interrupt);
                    peer.send(stop).await.map_err(refused)?;
                    continue;
                }
            };
            let frame = match frame {
                None => return Err(failed("the session ended before its answer")),
                Some(Err(haest::transport::TransportError::NotAFrame(_))) => continue,
                Some(frame) => frame.map_err(refused)?,
            };
            match frame.body {
                Body::Wire(Outbound::Reply(reply)) if reply.id == id => {
                    break reply_result(&reply).map_err(refused)?;
                }
                Body::Wire(Outbound::ApprovalAsk(ask)) => {
                    *asked = true;
                    let id = short(&frame.sid);
                    let what = format!(
                        "Waits for your answer to: {}. haest attach {id}",
                        ask.description
                    );
                    show(&self.step.rule, &what).await;
                }
                Body::Loop(LoopEvent::Assistant { message }) if frame.path.is_main() => {
                    text = message.text();
                }
                _ => {}
            }
        };
        let after = now(peer).await.map_err(failed)?;
        let cost = after.usd.unwrap_or_default() - before.usd.unwrap_or_default();
        self.step.spent(cost.max(0.0));
        if let Some(name) = &self.name {
            // A `/clear` made it another session.
            let _ = name_is.send((name.clone(), after.session.clone()));
        }
        let mut gave = Map::new();
        gave.insert(
            "json".into(),
            serde_json::from_str(text.trim()).unwrap_or_default(),
        );
        gave.insert("text".into(), json!(text));
        gave.insert("session".into(), json!(after.session));
        gave.insert("cost_usd".into(), json!(cost.max(0.0)));
        let end = end.unwrap_or_default();
        if end["stopReason"] == json!(StopReason::EndTurn) {
            return Ok(gave);
        }
        let why = end["error"].as_str().or(end["stopReason"].as_str());
        let why = why.unwrap_or("it did not say why");
        Err((format!("the session did not finish: {why}"), gave))
    }

    fn prompt(&self) -> String {
        let step = &self.step;
        format!(
            "[The automation {} started this turn: run {}, by its `{}` trigger. Nobody is there to answer a question. Your answer goes to the rule's next steps.]\n\n{}{}",
            step.rule,
            step.run,
            plain(&step.input["event"]["trigger"]),
            plain(&step.with["prompt"]),
            step.quoted(MAX_DATA),
        )
    }
}

/// `path` with the human's own directory for a `~` it starts with.
fn home_path(path: &str, home: &Path) -> PathBuf {
    match Path::new(path).strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.into(),
    }
}

/// The `haest` on PATH, which is how the human starts it: a wrapper there
/// may hand it its keys, and the supervisor has none. Else this one.
fn program() -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&path).map(|dir| dir.join("haest"));
    let mut found = found.filter(|path| fs::metadata(path).is_ok_and(|at| at.is_file()));
    match found.next() {
        Some(found) => Ok(found),
        None => std::env::current_exe().map_err(|e: io::Error| e.to_string()),
    }
}

/// What a session says of itself now.
async fn now(peer: &mut UnixPeer) -> Result<Snapshot, String> {
    let now = soon(peer.call(Request::Snapshot, |_| {})).await?;
    serde_json::from_value(now.unwrap_or_default()).map_err(|e| e.to_string())
}

async fn soon<T>(
    answer: impl Future<Output = Result<T, haest::transport::TransportError>>,
) -> Result<T, String> {
    match tokio::time::timeout(SOON, answer).await {
        Ok(answer) => answer.map_err(|e| report(&e)),
        Err(_) => Err(format!("no answer in {} s", SOON.as_secs())),
    }
}

/// End the session, and wait until it has: the next run resumes it.
async fn close(mut peer: UnixPeer) {
    let _ = peer.send(Request::Control(Control::Close)).await;
    while let Some(Ok(_)) = peer.recv().await {}
}
