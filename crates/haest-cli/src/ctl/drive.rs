//! What `haest ctl` asks of a socket with `command` access: input, an
//! interrupt, a stop, and (EXPERIMENTAL) a waiting turn's event.

use std::{path::Path, process::ExitCode, time::Duration};

use haest::{
    StopReason,
    core::{error::report, remedy::Limit},
    session::Body,
    transport::TransportError,
    wire::{Control, Outbound, Request},
};
use serde::Deserialize;
use serde_json::Value;

use super::{ANSWER_WAIT, answered, connect};
use crate::{
    render::{EndText, Ending, inert},
    say::errln,
    waits::WAITING,
};

/// Input for it, as another program's; waits for the turn it joins to end.
pub(super) async fn send(dir: &Path, id: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("nothing to send".into());
    }
    let mut peer = connect(dir, id).await?;
    let turn = Request::turn(text);
    let end = answered(Ok(peer.call(turn, |_| {}).await))?.unwrap_or_default();
    for line in told(&end) {
        errln!("{}", inert(&line));
    }
    Ok(())
}

/// What `ctl send` says of a turn's reply, line by line, by the rule the
/// conversation's own terminal follows ([`Ending`]): haest's stop text as
/// it is, or "The turn ended (...)" with what failed if anything did; then
/// how to go on after a turn cap. That line names the cap that stopped the
/// turn, since the stop reason cannot (a request too big ends a turn
/// `error`), else the stop reason. A stop reason or a `limit` this haest
/// does not know (a newer one's) reads as `error` and as none, as a
/// `turn_end`'s does.
fn told(end: &Value) -> Vec<String> {
    let word = end["stopReason"].as_str().unwrap_or("-");
    let limit = Limit::deserialize(&end["limit"]).ok();
    let stop_reason = word.parse().unwrap_or(StopReason::Error);
    let ending = Ending::of(stop_reason, end["error"].as_str(), limit);
    let how = limit.and_then(|l| l.stop_label());
    let how = how.unwrap_or_else(|| word.to_string());
    let first = match ending.text {
        EndText::Stopped(text) => text.to_string(),
        EndText::Failed(error) => format!("The turn ended ({how}): {error}"),
        EndText::Unsaid => format!("The turn ended ({how})."),
    };
    std::iter::once(first)
        .chain(ending.hint.map(String::from))
        .collect()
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
        Body::Wire(Outbound::Hello(hello)) => hello.session.clone(),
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A turn cap's stop: its stop text as it is, then how to go on. A
    /// failed turn: one line, naming the cap that stopped it, with what
    /// failed. A limit this haest does not know reads as none, a stop
    /// reason it does not know as a failure, and an interrupt's text is
    /// not shown.
    #[test]
    fn a_turns_reply_is_told_by_the_terminals_rule() {
        let stopped = "Turn stopped: it made 40 model calls, the cap is 40.";
        let capped =
            json!({"stopReason": "max_tokens", "error": stopped, "limit": Limit::TurnSteps(40)});
        let hint = Limit::TurnSteps(40).next_turn_hint().unwrap();
        assert_eq!(told(&capped), [stopped, hint]);

        let failed = "the request is ~137 tokens and the cap is 10, so it was not sent.";
        let cap = Limit::RequestTokens(10).stop_label().unwrap();
        let too_big =
            json!({"stopReason": "error", "error": failed, "limit": Limit::RequestTokens(10)});
        let lines = told(&too_big);
        assert!(
            lines.len() == 1 && lines[0].contains(&cap) && lines[0].contains(failed),
            "{lines:?}"
        );

        let newer = json!({"stopReason": "error", "error": failed, "limit": {"setting": "max_moons", "value": 1}});
        let none = json!({"stopReason": "error", "error": failed});
        assert_eq!(told(&newer), told(&none));
        let later = json!({"stopReason": "paused_for_ever", "error": failed});
        let lines = told(&later);
        assert!(
            lines.len() == 1 && lines[0].contains("paused_for_ever") && lines[0].contains(failed),
            "{lines:?}"
        );

        let interrupted = json!({"stopReason": "aborted", "error": "partial text"});
        assert!(!told(&interrupted).concat().contains("partial text"));
    }
}
