//! What arrives while the prompt waits for a line (`wake_on_arrival`, PLAN
//! D93), at the line prompt and in the TUI's pane alike: a model scripted
//! for each kind of arrival, set off by the test, never by a clock. The
//! background work waits for a file the test makes (`go`); a peer's input
//! is sent when the test sends it.

use std::{os::fd::OwnedFd, path::PathBuf, process::Command, time::Duration};

use haest::core::testing::task_notifications;
use serde_json::{Value, json};

use super::{
    ControlDir, FakeModel, Home, Reply,
    background::{Peer, answered},
    first_user,
    pty::{Pty, sized, words},
    reaped::Reaped,
    session::{Seat, on_terminal},
    ty,
};

/// What arrives while the prompt waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// A background job exits.
    Job,
    /// A background subagent answers.
    Answered,
    /// A background subagent's model call fails.
    Failed,
    /// A background subagent stops at its cap on model calls.
    Capped,
    /// A Code program in the background ends.
    Program,
    /// Another program sends input over the control socket.
    Peer,
    /// A background subagent asks for an approval, then answers.
    Approval,
}

/// How a front end is driven.
pub(crate) struct Front {
    /// Its flags, beside the model's and the real workspace's.
    pub(crate) flags: &'static [&'static str],
    /// Its Enter.
    pub(crate) enter: &'static str,
    /// What the test does as haest starts (the pane asks the terminal
    /// about itself).
    pub(crate) start: fn(&mut Pty),
    /// Waits until the prompt reads, drawn past byte `since`.
    pub(crate) reads: fn(&Pty, usize) -> bool,
    /// Waits until the approval asked past byte `since` takes keys; the
    /// terminal had dropped what was typed ahead `flushed` times before.
    pub(crate) asked: fn(&Pty, usize, usize) -> bool,
    /// Whether what the terminal showed from the set-off up to the woken
    /// turn's answer says the read gave way to that turn: a turn drawn
    /// above a prompt that still reads would pass every other check.
    pub(crate) gave_way: fn(&str) -> bool,
    /// Its environment, beside the run's own.
    pub(crate) vars: &'static [(&'static str, &'static str)],
}

/// The model's first answer, before anything arrives.
const STARTED: &str = "Started it.";
/// The model's answer to what arrived.
const WOKE: &str = "Woke on its own.";
/// The model's answer to the human's line.
const MINE: &str = "Got your line.";
/// What the human has typed when it arrives.
const HALF: &str = "half typed";
/// The conversation's first line.
const FIRST: &str = "start it";
/// A subagent's prompt starts so.
const SUBTASK: &str = "SUBTASK";
/// What a peer sends.
const PEERS: &str = "a peer says hello";
/// A command that ends once the test makes the file `go`.
const UNTIL_GO: &str = "until [ -e go ]; do sleep 0.05; done";
/// How long any one step may take.
const WAIT: Duration = Duration::from_secs(30);

/// The text of `message`.
fn text(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    }
}

/// The messages a request `body` sent.
fn messages(body: &Value) -> Vec<Value> {
    body["messages"].as_array().cloned().unwrap_or_default()
}

/// The text of the last user message a request `body` sent.
pub(crate) fn last_user(body: &Value) -> String {
    let messages = messages(body);
    messages
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .map(text)
        .unwrap_or_default()
}

/// A Bash call with its own id.
fn bash_call(id: &str, command: &str) -> Reply {
    let input = json!({"command": command, "description": command});
    Reply::ToolWithId(id.into(), "Bash".into(), input)
}

impl Arrival {
    /// The flags this kind needs.
    fn flags(self) -> &'static [&'static str] {
        match self {
            Self::Job | Self::Peer => &["--tools", "bash"],
            Self::Answered | Self::Failed | Self::Approval => &["--tools", "bash", "--agents"],
            Self::Capped => &["--tools", "bash", "--agents", "--subagent-steps", "1"],
            Self::Program => &[
                "--tools",
                "bash",
                "--code",
                "--code-background",
                "--code-tools",
                "Bash",
            ],
        }
    }

    /// Main's call that starts the background work; None: nothing to
    /// start (a peer's input comes from outside).
    fn start(self) -> Option<Reply> {
        let background = |name: &str, input: Value| Some(Reply::Tool(name.into(), input));
        match self {
            Self::Job => background(
                "Bash",
                json!({"command": UNTIL_GO, "description": "wait", "run_in_background": true}),
            ),
            Self::Program => background(
                "Code",
                json!({
                    "code": format!("await tools.Bash({{command: '{UNTIL_GO}', description: 'wait'}}); return 'the program is done'"),
                    "description": "wait",
                    "run_in_background": true,
                }),
            ),
            Self::Peer => None,
            _ => background(
                "Agent",
                json!({"description": "sub", "prompt": format!("{SUBTASK}: wait, then answer"), "run_in_background": true}),
            ),
        }
    }

    /// The subagent's answer to `body`: it waits for `go`, then answers as
    /// its kind does.
    fn subagent(self, body: &Value) -> Reply {
        let results = messages(body)
            .iter()
            .filter(|m| m["role"] == "tool")
            .count();
        match (self, results) {
            (_, 0) => bash_call("sub-1", UNTIL_GO),
            (Self::Failed, _) => Reply::Fail,
            (Self::Approval, 1) => bash_call("sub-2", "rm -rf build"),
            _ => Reply::Text("the subagent's answer".into()),
        }
    }

    /// Main's answer to `body`.
    fn main(self, body: &Value) -> Reply {
        let last = messages(body).last().cloned().unwrap_or_default();
        if last["role"] == "tool" {
            return Reply::Text(STARTED.into());
        }
        match last_user(body).as_str() {
            FIRST => self.start().unwrap_or_else(|| Reply::Text(STARTED.into())),
            HALF => Reply::Text(MINE.into()),
            _ => Reply::Text(WOKE.into()),
        }
    }

    /// Whether `input` is the turn this arrival woke: the job's command, the
    /// peer's words, or the block (T172) of the subagent or the program
    /// ending as it does.
    fn woke(self, input: &str) -> bool {
        let ended = |status: &str, task: Option<&str>| {
            task_notifications(input)
                .iter()
                .any(|n| n.status.as_deref() == Some(status) && task.is_none_or(|t| n.task_id == t))
        };
        match self {
            Self::Job => input.contains(UNTIL_GO),
            Self::Answered | Self::Approval => ended("completed", None),
            Self::Failed => ended("failed", None),
            Self::Capped => ended("killed", None),
            Self::Program => ended("completed", Some("c1")),
            Self::Peer => input.contains(PEERS),
        }
    }
}

/// A run set up for `arrival`: its home, its model, and for a peer's input
/// the control dir its command socket is in.
struct Woken {
    arrival: Arrival,
    home: Home,
    model: FakeModel,
    control: Option<ControlDir>,
}

impl Woken {
    fn new(arrival: Arrival, name: &str) -> Self {
        let home = Home::new(name);
        let model = FakeModel::routed(move |body| {
            Some(if first_user(body).contains(SUBTASK) {
                arrival.subagent(body)
            } else {
                arrival.main(body)
            })
        });
        home.serve(&model);
        std::fs::create_dir_all(home.0.join("w/build")).unwrap();
        let control = (arrival == Arrival::Peer).then(|| ControlDir::new(name));
        Self {
            arrival,
            home,
            model,
            control,
        }
    }

    /// haest for `front` on the terminal `end`.
    fn command(&self, front: &Front, end: &OwnedFd) -> Command {
        let model = ["-m", "local:m", "--workspace", "real"];
        let flag = self.control.as_ref().map(ControlDir::flag);
        let socket = match &flag {
            Some(flag) => vec!["--control-socket", "command", flag.as_str()],
            None => Vec::new(),
        };
        let args = [
            &model[..],
            front.flags,
            self.arrival.flags(),
            &socket[..],
            &[FIRST],
        ]
        .concat();
        let mut command = self.home.command(&args);
        command.envs(front.vars.iter().copied());
        on_terminal(&mut command, end, Seat::Detached);
        command
    }

    /// The last user message of each of main's requests so far.
    fn sent(&self) -> Vec<String> {
        (self.model.requests().iter())
            .filter(|body| !first_user(body).contains(SUBTASK))
            .map(last_user)
            .collect()
    }

    /// The file the background work waits for.
    fn go(&self) -> PathBuf {
        self.home.0.join("w/go")
    }

    /// The run has a command socket too (in a control dir of its own,
    /// named `name`), for a watcher on its stream ([`Self::watch`]).
    fn with_socket(mut self, name: &str) -> Self {
        self.control.get_or_insert_with(|| ControlDir::new(name));
        self
    }

    /// A program that follows the run's stream from its start: the run
    /// has a socket ([`Self::with_socket`]).
    fn watch(&self) -> Peer {
        let control = self.control.as_ref().expect("a run with a socket");
        let mut peer = Peer::connect(control, &control.sid());
        peer.send(json!({"type": "events", "after": 0, "follow": true}));
        peer
    }

    /// What arrives is set off; a peer's `haest ctl send` runs until its
    /// turn ends.
    fn set_off(&self) -> Option<Reaped> {
        let control = self.control.as_ref();
        let Some(control) = control.filter(|_| self.arrival == Arrival::Peer) else {
            std::fs::write(self.go(), "").unwrap();
            return None;
        };
        let flag = control.flag();
        let send = ["ctl", "send", &control.sid(), PEERS, flag.as_str()];
        Some(Reaped(self.home.command(&send).spawn().unwrap()))
    }
}

/// Where `what` first shows on `screen`, or its end.
fn at(screen: &str, what: &str) -> usize {
    screen.find(what).unwrap_or(screen.len())
}

/// What `screen` showed from byte `at` on, from the first character
/// boundary there: a character cut off at the end of an earlier read was
/// one replacement character then.
pub(crate) fn since(screen: &str, at: usize) -> &str {
    let at = (at..=screen.len())
        .find(|&i| screen.is_char_boundary(i))
        .unwrap_or(screen.len());
    &screen[at..]
}

/// `arrival` lands while the prompt waits with half a line typed: its turn
/// runs with no key pressed (an approval it asks is answered with none
/// pressed first), the half-typed line is still there after that turn,
/// and Enter sends it whole.
pub(crate) fn wakes(front: &Front, arrival: Arrival, name: &str) {
    let woken = Woken::new(arrival, name);
    let (mut pty, end) = sized(80, 24);
    let mut child = Reaped(woken.command(front, &end).spawn().unwrap());
    // What went wrong: the screen, and main's turns as the model got them.
    let why = |pty: &Pty, what: &str| {
        format!("{arrival:?}: {what}\n{}\n{:#?}", pty.screen(), woken.sent())
    };
    (front.start)(&mut pty);
    let started = pty.wait_for(WAIT, |s| s.contains(STARTED));
    assert!(started, "{}", why(&pty, "no first answer"));
    let at_start = at(&pty.screen(), STARTED);
    assert!((front.reads)(&pty, at_start), "{}", why(&pty, "no prompt"));
    pty.type_keys(HALF);
    let (at_set_off, flushed) = (pty.screen().len(), pty.flushes());
    let early = pty.screen().contains(WOKE);
    assert!(!early, "{}", why(&pty, "it came before it was set off"));
    let mut peer = woken.set_off();
    if arrival == Arrival::Approval {
        let asked = (front.asked)(&pty, at_set_off, flushed);
        assert!(asked, "{}", why(&pty, "the approval waited for a key"));
        pty.type_keys(&format!("y{}", front.enter));
    }
    let woke = pty.wait_for(WAIT, |s| s.contains(WOKE));
    assert!(woke, "{}", why(&pty, "its turn waited for a key"));
    let screen = pty.screen();
    let then = since(&screen, at_set_off);
    let then = &then[..then.find(WOKE).unwrap_or(then.len())];
    let gave_way = (front.gave_way)(then);
    assert!(gave_way, "{}", why(&pty, "the read never gave way"));
    if let Some(peer) = &mut peer {
        let sent = peer.exits(WAIT);
        assert!(
            sent,
            "{}",
            why(&pty, "the peer's send did not end with its turn")
        );
    }
    // Drawn again under the woken turn's answer: the prompt's line, or the
    // composer (its words: the pane moves the cursor over the blank).
    let kept = |s: &str| {
        s.rfind(WOKE)
            .is_some_and(|at| words(&s[at..]).windows(2).any(|w| w == ["half", "typed"]))
    };
    let kept = pty.wait_for(WAIT, kept);
    assert!(kept, "{}", why(&pty, "the half-typed line is gone"));
    pty.type_keys(front.enter);
    let mine = pty.wait_for(WAIT, |s| s.contains(MINE));
    assert!(mine, "{}", why(&pty, "the human's line never ran"));
    let sent = woken.sent();
    let woke_on = sent.iter().position(|u| arrival.woke(u));
    let then = sent.iter().position(|u| u == HALF);
    let in_order = woke_on.is_some() && woke_on < then;
    assert!(in_order, "{}", why(&pty, "not woken by it, then the line"));
    if arrival == Arrival::Approval {
        let removed = !woken.home.0.join("w/build").exists();
        assert!(removed, "{}", why(&pty, "the yes did not reach the ask"));
    }
    pty.type_keys("\x04");
    let quit = child.exits(Duration::from_secs(20));
    assert!(quit, "Ctrl+D did not quit:\n{}", pty.screen());
}

/// A line in the history, for Ctrl+R to search: rustyline searches none
/// in an empty one.
const OLD: &str = "an old line";
/// rustyline's prompt while the human searches the history.
const SEARCHING: &str = "(reverse-i-search)";
/// rustyline's prompt opens: bracketed paste on, then its first draw.
const PROMPT_OPENS: &str = "\x1b[?2004h\x1b[?2026h";
/// What an approval says once the prompt has not given way to it.
const AT_ENTER: &str = "press Enter at the prompt to answer it";

/// `arrival` lands while the human searches the line prompt's history
/// (Ctrl+R) with half a line typed: rustyline prints nothing above its
/// prompt then, nor draws what the read could give way at.
/// - A turn that starts by itself runs meanwhile. Once the search ends
///   (Ctrl+G), the read gives way, and the whole turn shows where the
///   prompt was before the prompt opens again: none of it waits in
///   rustyline's printer for the next read.
/// - An approval sees the read held in the search (`Reader::for_ask`, in
///   `term/reader.rs`), then says it waits for Enter, which shows once the
///   search ends; the prompt reads on, and the approval is asked once Enter
///   ends the line.
pub(crate) fn wakes_once_a_search_ends(front: &Front, arrival: Arrival, name: &str) {
    let woken = Woken::new(arrival, name).with_socket(name);
    let history = woken.home.0.join(".local/share/haest/history");
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(&history, format!("#V2\n{OLD}\n")).unwrap();
    let (mut pty, end) = sized(80, 24);
    let mut child = Reaped(woken.command(front, &end).spawn().unwrap());
    let why = |pty: &Pty, what: &str| {
        format!("{arrival:?}: {what}\n{}\n{:#?}", pty.screen(), woken.sent())
    };
    (front.start)(&mut pty);
    let started = pty.wait_for(WAIT, |s| s.contains(STARTED));
    assert!(started, "{}", why(&pty, "no first answer"));
    let at_start = at(&pty.screen(), STARTED);
    assert!((front.reads)(&pty, at_start), "{}", why(&pty, "no prompt"));
    let mut watcher = woken.watch();
    pty.type_keys(HALF);
    pty.type_keys("\x12");
    let searching = pty.wait_for(WAIT, |s| s.contains(SEARCHING));
    assert!(searching, "{}", why(&pty, "Ctrl+R searched nothing"));
    let at_set_off = pty.screen().len();
    woken.set_off();
    // Seen on the stream, never on the screen: the search holds the prompt.
    let notice = |f: &Value| f["text"].as_str().is_some_and(|t| t.contains(AT_ENTER));
    let seen = if arrival == Arrival::Approval {
        watcher.until(|f| ty(f) == "notice" && notice(f))
    } else {
        watcher.until(|f| answered(std::slice::from_ref(f), WOKE))
    };
    assert!(!seen.is_empty(), "{}", why(&pty, "nothing seen"));
    let at_search_end = pty.screen().len();
    pty.type_keys("\x07");
    if arrival == Arrival::Approval {
        let told = pty.wait_for(WAIT, |s| since(s, at_search_end).contains(AT_ENTER));
        assert!(told, "{}", why(&pty, "not told to press Enter"));
        let screen = pty.screen();
        let asked_early = since(&screen, at_set_off).contains("[y]es / [a]lways");
        assert!(!asked_early, "{}", why(&pty, "asked over the open prompt"));
        let (at_enter, flushed) = (pty.screen().len(), pty.flushes());
        pty.type_keys(front.enter);
        let asked = (front.asked)(&pty, at_enter, flushed);
        assert!(asked, "{}", why(&pty, "Enter did not let it ask"));
        pty.type_keys(&format!("y{}", front.enter));
        let removed = pty.wait_for(WAIT, |_| !woken.home.0.join("w/build").exists());
        assert!(removed, "{}", why(&pty, "the yes did not reach the ask"));
        let mine = pty.wait_for(WAIT, |s| s.contains(MINE));
        assert!(mine, "{}", why(&pty, "the human's line never ran"));
        return;
    }
    let kept = |s: &str| {
        s.rfind(WOKE)
            .is_some_and(|at| words(&s[at..]).windows(2).any(|w| w == ["half", "typed"]))
    };
    let kept = pty.wait_for(WAIT, kept);
    assert!(kept, "{}", why(&pty, "the half-typed line is gone"));
    let screen = pty.screen();
    let after = since(&screen, at_search_end);
    let in_place = at(after, WOKE) < at(after, PROMPT_OPENS);
    assert!(in_place, "{}", why(&pty, "drawn after the prompt opened"));
    pty.type_keys(front.enter);
    let mine = pty.wait_for(WAIT, |s| s.contains(MINE));
    assert!(mine, "{}", why(&pty, "the human's line never ran"));
    pty.type_keys("\x04");
    let quit = child.exits(Duration::from_secs(20));
    assert!(quit, "Ctrl+D did not quit:\n{}", pty.screen());
}
