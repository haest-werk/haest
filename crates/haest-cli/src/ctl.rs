//! `haest ctl`: watch and drive a haest that runs elsewhere on this machine,
//! over its control socket (the `control_socket` setting). The socket says
//! what it allows: a `watch` one shows the conversation, a `command` one
//! takes input, an interrupt and (EXPERIMENTAL) a waiting turn's event too.

#[cfg(feature = "daemon")]
mod logs;

use std::{
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

use haest::{
    config::Config,
    core::{error::report, session::iso_utc},
    session::{Body, Frame},
    transport::{TransportError, UnixPeer, connect_session, running_sessions},
    wire::{Control, Level, Outbound, Request},
};
use serde_json::{Value, json};

use crate::{
    args::Ctl,
    palette,
    render::{Renderer, TerminalOptions, inert, spend},
    say::{errln, outln},
    term::Term,
    waits::{WAITING, WakeCtl, payload_of},
};

/// How long a question that is not a turn may take.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

/// `cmd`, as `config` says: the control sockets in its control dir, haest's
/// data (the background sessions' logs) in its data dir, and the markdown
/// and the theme `events` draws in.
pub(crate) async fn run(cmd: Ctl, config: &Config) -> ExitCode {
    let dir = &config.control_dir();
    let done = match cmd {
        Ctl::List { json } => {
            list(dir, json).await;
            Ok(())
        }
        Ctl::Inspect { id, json } => inspect(dir, &id, json).await,
        Ctl::Events {
            id,
            after,
            follow,
            json,
        } => {
            // No spinner: nothing here ticks it, only a conversation's own
            // terminal (`term::show`).
            let opts = TerminalOptions {
                json,
                markdown: config.markdown,
                ..TerminalOptions::default()
            };
            let mut term = Renderer::terminal(opts).watching();
            // The theme's colors, where haest draws in color; `install`
            // queries the terminal only where stderr is the one drawn on.
            if !json
                && term.draws_color()
                && let Some(note) = palette::install(&config.theme, &config.settings)
            {
                term.notice(Level::Warning, &note);
            }
            events(dir, &id, after, follow, term).await
        }
        Ctl::Send { id, text } => send(dir, &id, &text.join(" ")).await,
        Ctl::Interrupt { id } => interrupt(dir, &id).await,
        Ctl::Stop { id } => stop(dir, &id).await,
        #[cfg(feature = "daemon")]
        Ctl::Logs { id, follow } => logs::show(dir, &config.settings.data_dir, &id, follow).await,
        Ctl::Wake(WakeCtl { id, event, payload }) => {
            match wake(dir, &id, &event, payload_of(payload.as_deref())).await {
                Ok(code) => return code,
                Err(why) => Err(why),
            }
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            errln!("haest: {}", inert(&why));
            ExitCode::FAILURE
        }
    }
}

/// One line per running haest with a control socket, oldest first.
async fn list(dir: &Path, json: bool) {
    let found = running_sessions(dir).await;
    if json {
        let rows: Vec<Value> = found
            .iter()
            .map(|r| {
                json!({
                    "sid": r.discovery.sid,
                    "session": r.session(),
                    "model": r.model_spec(),
                    "pid": r.discovery.pid,
                    "access": r.discovery.access,
                    "startedMs": r.discovery.started_ms,
                    "background": r.discovery.detached,
                })
            })
            .collect();
        outln!("{}", Value::Array(rows));
        return;
    }
    if found.is_empty() {
        errln!("No haest with a control socket runs here.");
    }
    for r in &found {
        let when = iso_utc(r.discovery.started_ms);
        let row = format!(
            "{} {}Z  {}  {:7}  {}  pid {}{}",
            &when[..10],
            &when[11..16],
            r.discovery.sid,
            r.discovery.access,
            r.model_spec(),
            r.discovery.pid,
            if r.discovery.detached {
                "  background"
            } else {
                ""
            }
        );
        outln!("{}", inert(&row));
    }
}

/// The conversation now.
async fn inspect(dir: &Path, id: &str, json: bool) -> Result<(), String> {
    let mut peer = connect(dir, id).await?;
    let ask = peer.call(Request::Snapshot, |_| {});
    let now = answered(tokio::time::timeout(ANSWER_WAIT, ask).await)?.unwrap_or_default();
    if json {
        outln!("{now}");
        return Ok(());
    }
    let field = |k: &str| inert(now[k].as_str().unwrap_or("-")).into_owned();
    outln!("session   {}", field("session"));
    outln!("model     {}", field("model"));
    if let Some(effort) = now["effort"].as_str() {
        outln!("effort    {}", inert(effort));
    }
    outln!("state     {}", field("state"));
    outln!("messages  {}", now["messages"]);
    outln!("queued    {}", now["queued"]);
    if let Some(cost) = cost(&now) {
        outln!("cost      {cost}");
    }
    Ok(())
}

/// What the conversation has cost as the snapshot `now` says it, marked
/// when some of it is an estimate; None when it keeps no ledger.
fn cost(now: &Value) -> Option<String> {
    let estimated = now["usdEstimated"].as_bool().unwrap_or(false);
    now["usd"].as_f64().map(|usd| spend(usd, estimated))
}

/// Its stream: what the ring holds after `after`, then with `follow` every
/// new frame until the conversation ends. Shown as `term` shows it (one
/// JSON line per frame with `--json`).
async fn events(
    dir: &Path,
    id: &str,
    after: u64,
    follow: bool,
    mut term: Term,
) -> Result<(), String> {
    let ran = frames(dir, id, after, follow, &mut term).await;
    // The stream may stop in the middle of an answer: what is held of it is
    // drawn.
    term.ended();
    ran
}

/// [`events`]' frames, each shown on `term`.
async fn frames(
    dir: &Path,
    id: &str,
    after: u64,
    follow: bool,
    term: &mut Term,
) -> Result<(), String> {
    let mut peer = connect(dir, id).await?;
    let ask = Request::Events { after, follow };
    peer.call(ask, |frame| show(term, frame))
        .await
        .map_err(|e| report(&e))?;
    if !follow {
        return Ok(());
    }
    while let Some(frame) = peer.recv().await {
        match frame {
            Ok(frame) => show(term, &frame),
            Err(TransportError::NotAFrame(_)) => {}
            Err(e) => return Err(report(&e)),
        }
    }
    Ok(())
}

fn show(term: &mut Term, frame: &Frame) {
    // A connection's own frames are not the conversation's.
    if !matches!(
        frame.body,
        Body::Wire(Outbound::Hello { .. } | Outbound::Reply { .. })
    ) {
        term.frame(frame, Instant::now());
    }
}

/// Input for it, as another program's; waits for the turn it joins to end.
async fn send(dir: &Path, id: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("nothing to send".into());
    }
    let mut peer = connect(dir, id).await?;
    let turn = Request::turn(text);
    let end = answered(Ok(peer.call(turn, |_| {}).await))?.unwrap_or_default();
    let stop = end["stopReason"].as_str().unwrap_or("-");
    match end["error"].as_str() {
        Some(error) => errln!("The turn ended ({}): {}", inert(stop), inert(error)),
        None => errln!("The turn ended ({}).", inert(stop)),
    }
    Ok(())
}

/// Stop its running turn, if one runs.
async fn interrupt(dir: &Path, id: &str) -> Result<(), String> {
    let mut peer = connect(dir, id).await?;
    let stop = Request::Control(Control::Interrupt);
    answered(tokio::time::timeout(ANSWER_WAIT, peer.call(stop, |_| {})).await)?;
    errln!("Interrupted.");
    Ok(())
}

/// How long a stop waits: the running turn stops, then everything it
/// started, and the session is saved.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// End the conversation: its running turn stops and its session is saved.
async fn stop(dir: &Path, id: &str) -> Result<(), String> {
    let mut peer = connect(dir, id).await?;
    let session = match &peer.hello().body {
        Body::Wire(Outbound::Hello { session, .. }) => session.clone(),
        _ => String::new(),
    };
    let close = Request::Control(Control::Close);
    let reply = tokio::time::timeout(STOP_WAIT, peer.call(close, |_| {})).await;
    match reply {
        Ok(Ok(_) | Err(TransportError::Ended)) => {}
        Ok(Err(e)) => return Err(report(&e)),
        Err(_) => return Err(format!("no answer in {} s", STOP_WAIT.as_secs())),
    }
    errln!(
        "Stopped: its session is saved (haest --resume {} goes on with it).",
        inert(&session)
    );
    Ok(())
}

/// Send `event` to its turn that waits for it: once recorded, that turn
/// goes on there. How `haest ctl wake` exits: 0 sent, 75 ([`WAITING`])
/// refused for now (a turn runs: send it again once it waits); Err for any
/// other refusal.
async fn wake(dir: &Path, id: &str, event: &str, payload: Value) -> Result<ExitCode, String> {
    if event.trim().is_empty() {
        return Err("wake needs an event".into());
    }
    let mut peer = connect(dir, id).await?;
    let event = event.trim().to_string();
    let wake = Request::Control(Control::Wake {
        event: event.clone(),
        payload,
    });
    let reply = tokio::time::timeout(ANSWER_WAIT, peer.call(wake, |_| {})).await;
    if let Ok(Err(TransportError::RetryLater(why))) = &reply {
        errln!("haest: {}", inert(why));
        return Ok(ExitCode::from(WAITING));
    }
    answered(reply)?;
    errln!(
        "Sent the event \"{}\": the turn that waited for it goes on.",
        inert(&event)
    );
    Ok(ExitCode::SUCCESS)
}

/// The session in `dir` whose id is `id`, or starts with it when only one's
/// does.
pub(crate) async fn connect(dir: &Path, id: &str) -> Result<UnixPeer, String> {
    connect_session(dir, id).await.map_err(|e| match e {
        TransportError::NoSession(_) => format!("{e} (haest ctl list lists them)"),
        e => report(&e),
    })
}

/// A reply's result, or why there is none.
fn answered(
    reply: Result<Result<Option<Value>, TransportError>, tokio::time::error::Elapsed>,
) -> Result<Option<Value>, String> {
    match reply {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(e)) => Err(report(&e)),
        Err(_) => Err(format!("no answer in {} s", ANSWER_WAIT.as_secs())),
    }
}

#[cfg(test)]
mod tests;
