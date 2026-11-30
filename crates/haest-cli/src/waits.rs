//! EXPERIMENTAL durable turns on the command line: the event `--wake` and
//! `haest ctl wake` send, print mode with a resumed turn that goes on or
//! waits, and its exit code 75.

use std::process::ExitCode;

use haest::{
    TurnOutcome,
    core::error::report,
    runtime::WakeError,
    session::{Body, Hub},
};
use serde_json::Value;

use crate::term::Runtime;

/// How a print-mode run exits when its durable turn waits: EX_TEMPFAIL,
/// run it again later.
pub(crate) const WAITING: u8 = 75;

/// `--wake EVENT[=PAYLOAD]`, one of the CLI's own flags.
#[derive(Debug, clap::Args)]
pub(crate) struct WakeFlag {
    /// EXPERIMENTAL: send EVENT (with PAYLOAD: JSON when it starts with { [ or ", else text; at most 16 KiB, which the model reads whole) to the resumed conversation's durable turn that waits for it, which then goes on. With --resume and --durable.
    #[arg(long, value_name = "EVENT[=PAYLOAD]", requires = "resume")]
    pub wake: Option<String>,
}

impl WakeFlag {
    /// The event and its payload, or None.
    pub(crate) fn event(&self) -> Option<(String, Value)> {
        let (event, payload) = match self.wake.as_deref()?.split_once('=') {
            Some((event, payload)) => (event, Some(payload)),
            None => (self.wake.as_deref()?, None),
        };
        Some((event.trim().to_string(), payload_of(payload)))
    }

    /// Why `--wake` cannot be taken when the conversation's turns are not
    /// `durable`: nothing waits for an event then. Ok without `--wake`.
    pub(crate) fn needs(&self, durable: bool) -> Result<(), &'static str> {
        match self.wake {
            Some(_) if !durable => {
                Err("--wake sends an event to a durable turn that waits for it: it needs --durable")
            }
            _ => Ok(()),
        }
    }
}

/// `haest ctl wake`'s arguments.
#[derive(Debug, clap::Args)]
pub(crate) struct WakeCtl {
    /// Its id, as `haest ctl list` shows it.
    pub id: String,
    /// The event's name, as its Wait call named it.
    pub event: String,
    /// What comes with it: JSON when it starts with { [ or ", else taken as text. At most 16 KiB: the model reads it whole, so send a path or a link to more.
    pub payload: Option<String>,
}

/// An event's payload as given on the command line: JSON when it starts
/// as an object, an array or a string (`{`, `[`, `"`) and parses, else the
/// text as a JSON string, so `1.10` or `true` stays what was typed; none is
/// `null`.
pub(crate) fn payload_of(text: Option<&str>) -> Value {
    let Some(text) = text else {
        return Value::Null;
    };
    let json = text.trim_start().starts_with(['{', '[', '"']);
    json.then(|| serde_json::from_str(text).ok())
        .flatten()
        .unwrap_or_else(|| Value::String(text.into()))
}

/// Where print mode's turns start in the stream, and whether it runs one
/// of its own: how it exits ([`Watch::exit_code`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Watch {
    since: u64,
    /// It asks nothing: a durable turn a resume goes on with runs alone.
    pub resumed: bool,
}

impl Watch {
    /// How print mode exits, its own turn having ended so (`code`): as the
    /// last turn of main ended when its own waited (a subagent's answer may
    /// have ended the wait while print mode settled, and main went on), or
    /// it ran none (a resumed turn went on by itself); else `code`.
    pub(crate) async fn exit_code(self, hub: &Hub, code: ExitCode) -> ExitCode {
        if !self.resumed && code != ExitCode::from(WAITING) {
            return code;
        }
        match last_main_end(hub, self.since).await {
            Some(end) => crate::run::exit_code(&end),
            None if self.resumed => ExitCode::FAILURE,
            None => code,
        }
    }
}

/// Before any turn runs: `--wake`'s event, recorded first (the resumed
/// conversation's waiting turn then goes on). Print mode asking nothing
/// (`input` empty) goes on with the turn the session stopped part way in,
/// or whose wait is over: it starts on its own. Err: how the run exits
/// instead, and why.
pub(crate) async fn before_turns(
    rt: &mut Runtime,
    flag: &WakeFlag,
    input: Option<&str>,
    hub: &Hub,
) -> Result<Watch, (u8, String)> {
    if let Some((event, payload)) = flag.event() {
        match rt.wake(&event, payload).await {
            // Its event came already, and the process stopped before the
            // turn went on: it is due, and goes on with what woke it.
            Ok(()) | Err(WakeError::Woken) => {}
            Err(e) => return Err((2, format!("--wake {event}: {}", report(&e)))),
        }
    }
    let resumed = input == Some("");
    if resumed && let Some(exit) = nothing_goes_on(rt) {
        return Err(exit);
    }
    let since = hub.last_seq();
    Ok(Watch { since, resumed })
}

/// Why a resumed `-p` run that asks nothing has nothing to go on with, and
/// how it exits; None when a turn goes on: one that stopped part way, or
/// one whose wait is over.
fn nothing_goes_on(rt: &Runtime) -> Option<(u8, String)> {
    if rt.unfinished_turn().is_some() {
        return None;
    }
    match rt.waiting() {
        Some(waiting) if waiting.due(haest::core::now_ms()) => None,
        Some(waiting) => Some((WAITING, hint_of(&rt.session_id(), waiting))),
        None => {
            let why = "nothing to ask: give a prompt, or pipe one on stdin (no turn of this session stopped part way)";
            Some((2, why.into()))
        }
    }
}

/// Print mode's word when its conversation waits: how to go on.
pub(crate) fn tell_it_waits(rt: &Runtime) {
    if let Some(waiting) = rt.waiting() {
        rt.hooks().info(&hint_of(&rt.session_id(), waiting));
    }
}

fn hint_of(id: &str, waiting: &haest::durable::Waiting) -> String {
    waits_hint(id, waiting.until, waiting.event.as_deref())
}

/// What `-p` says when its conversation waits until `until` and/or for
/// `event`: it does not wait with it, and how to go on. Each command says
/// `-w real`: durable turns on the command line need it, and one that came
/// from a flag is not in the session file.
fn waits_hint(id: &str, until: Option<u64>, event: Option<&str>) -> String {
    let mut ways = Vec::new();
    let resume = format!("haest --resume {id} --durable -w real");
    if let Some(until) = until {
        let at = haest::core::session::iso_utc(until);
        ways.push(format!("after {at}, run {resume} -p"));
    }
    if let Some(event) = event {
        let (bare, with) = (shell_word(event), quoted(&format!("{event}=PAYLOAD")));
        ways.push(format!(
            "send the event: {resume} --wake {bare} -p, or with a \
             payload (JSON, else text): {resume} --wake {with} -p"
        ));
    }
    format!("-p does not wait with it: {}", ways.join("; or "))
}

/// `word` as a shell takes it as it is: bare when it holds only plain
/// marks, else [`quoted`].
fn shell_word(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_.:/=-".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_string()
    } else {
        quoted(word)
    }
}

/// `word` in single quotes, each `'` in it as `'\''`: a POSIX shell reads
/// nothing in it.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// How the last turn of main the stream showed after `since` ended, read
/// from the stream's ring up to its last frame now: every turn that ended
/// before this is there, none is missed for a watch that lagged.
async fn last_main_end(hub: &Hub, since: u64) -> Option<TurnOutcome> {
    let upto = hub.last_seq();
    let mut frames = hub.subscribe(since);
    let mut last = None;
    while frames.last_seq() < upto {
        let Some(frame) = frames.recv().await else {
            break;
        };
        if frame.path.is_main()
            && let Body::Loop(haest::LoopEvent::TurnEnd {
                stop_reason, error, ..
            }) = &frame.body
        {
            let mut end = TurnOutcome::new(*stop_reason);
            end.error.clone_from(error);
            last = Some(end);
        }
    }
    last
}

#[cfg(test)]
mod tests;
