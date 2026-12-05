//! What `haest ctl` asks of a socket with `command` access: input, an
//! interrupt, a stop, and (EXPERIMENTAL) a waiting turn's event.

use std::{path::Path, process::ExitCode, time::Duration};

use haest::{
    core::error::report,
    session::Body,
    transport::TransportError,
    wire::{Control, Outbound, Request},
};
use serde_json::Value;

use super::{ANSWER_WAIT, answered, connect};
use crate::{render::inert, say::errln, waits::WAITING};

/// Input for it, as another program's; waits for the turn it joins to end.
pub(super) async fn send(dir: &Path, id: &str, text: &str) -> Result<(), String> {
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
pub(super) async fn interrupt(dir: &Path, id: &str) -> Result<(), String> {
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
pub(super) async fn stop(dir: &Path, id: &str) -> Result<(), String> {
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
pub(super) async fn wake(
    dir: &Path,
    id: &str,
    event: &str,
    payload: Value,
) -> Result<ExitCode, String> {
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
