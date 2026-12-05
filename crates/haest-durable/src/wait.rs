//! [`WaitTool`]: the model waits for a time or an event, and the durable
//! run waits with it.

use async_trait::async_trait;
use haest_core::{
    error::report,
    messages::ToolCall,
    now_ms,
    run::{RecordError, ToolRecord},
    session::iso_utc,
    tool::{JsonMap, ResumeCall, Tool, ToolContext, ToolError, ToolOutput, opt_num},
};
use serde_json::{Value, json};

use crate::{
    time::{parse_rfc3339, span},
    waiting::WaitState,
};

/// The Wait tool's name, as the model calls it.
pub const WAIT_TOOL_NAME: &str = "Wait";

/// EXPERIMENTAL: the model waits until a time, or until an event another
/// program sends, then goes on. Offer it only in a durable run (haest-runtime
/// offers it when the `durable` setting is on): the turn ends
/// [`Waiting`](haest_core::StopReason::Waiting), the conversation's session
/// file keeps the wait, and the run goes on where it stopped when the host
/// resumes it, after a restart too.
///
/// Input: `reason` (what it waits for, one line), and `seconds` (from now),
/// `until` (an RFC 3339 time, `2026-12-01T09:30:00Z`) and/or `event` (a name
/// the host delivers, with a payload). With a time and an event, the first
/// to come wakes it. A time already past answers at once.
///
/// The call records its wait ([`ToolContext::record`]) and answers that it
/// waits ([`ToolOutput::waiting`]). On resume ([`Tool::on_resume_call`]) it
/// answers with what woke it: the event and its payload, a message that came
/// in first, or the time; a record of a kind a newer haest added ends it
/// too, unread. When nothing did and the time has not come, it waits again.
/// The host arms its waker with the time and records an event on the
/// call's behalf ([`Waiting`](crate::Waiting)).
///
/// # Examples
///
/// ```
/// use haest_core::{ShutWorkspace, Tool, ToolContext};
/// use haest_durable::WaitTool;
/// use serde_json::json;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// // Outside a durable run there is nothing to wait in.
/// let input = json!({"seconds": 60, "reason": "the build"});
/// let ctx = ToolContext::new("/", ShutWorkspace).with_tool_call_id("c1");
/// let out = WaitTool.execute(input.as_object().unwrap().clone(), &ctx).await.unwrap();
/// assert!(out.is_error && !out.waits);
/// # }
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct WaitTool;

#[async_trait]
impl Tool for WaitTool {
    fn name(&self) -> &str {
        WAIT_TOOL_NAME
    }

    fn description(&self) -> String {
        "Wait until a time, or until an event arrives, then go on. Use it for something that \
         finishes later: a build, a deploy, a reply from someone else, a time of day. The \
         conversation stops while it waits, and goes on after a restart too; this call's result \
         says what woke it (the time, the event and what came with it, or a message that came in \
         first). Give `reason`, and `seconds` (from now), `until` (UTC, 2026-12-01T09:30:00Z) \
         and/or `event` (a name sent to this conversation). With a time and an event, the first \
         to come wakes it. Call it alone, as the last call of your answer."
            .into()
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "reason": {"type": "string", "description": "What you wait for, one line"},
                "seconds": {"type": "number", "description": "Wait this long, from now"},
                "until": {"type": "string", "description": "Wait until this time, RFC 3339 (2026-12-01T09:30:00Z)"},
                "event": {"type": "string", "description": "Wake when this event is sent to the conversation: a name of letters, digits and _ . : - (deploy.done)"}
            },
            "required": ["reason"]
        })
    }

    fn kind(&self) -> &str {
        "agent.wait"
    }

    /// A wait is a step of the turn of its own: never beside another call.
    fn read_only(&self) -> bool {
        false
    }

    fn on_resume_call(
        &self,
        _call: &ToolCall,
        records: &[ToolRecord],
    ) -> Result<ResumeCall, RecordError> {
        let states = records
            .iter()
            .map(ToolRecord::read)
            .collect::<Result<Vec<WaitState>, _>>()?;
        Ok(resumed(&states, now_ms()))
    }

    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let (until, event, reason) = asked(&input, now_ms())?;
        if !ctx.recorder().is_on() {
            return Ok(ToolOutput::error(
                "Wait needs a durable run: this conversation cannot wait.",
            ));
        }
        if event.is_none() && until.is_some_and(|u| u <= now_ms()) {
            return Ok(ToolOutput::text(
                "The time already came: nothing to wait for.",
            ));
        }
        let state = WaitState::Waiting {
            until,
            event: event.clone(),
            reason: reason.clone(),
        };
        ctx.record(&state)
            .await
            .map_err(|e| ToolError::Failed(report(&e)))?;
        Ok(ToolOutput::waiting(said(until, event.as_deref(), &reason)))
    }
}

/// The call's input: until when (ms since the Unix epoch), the event, the reason.
fn asked(input: &JsonMap, now: u64) -> Result<(Option<u64>, Option<String>, String), ToolError> {
    let text = |k: &str| input.get(k).and_then(Value::as_str).map(str::trim);
    let reason = text("reason")
        .filter(|r| !r.is_empty())
        .unwrap_or("no reason given");
    let event = text("event").filter(|e| !e.is_empty()).map(String::from);
    if let Some(e) = &event
        && !e
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c))
    {
        let why = format!(
            "`event` is a name of letters, digits and _ . : - (deploy.done, build:42), \
             so a shell and --wake take it as it is: {e}"
        );
        return Err(ToolError::Input(why));
    }
    let until = match (opt_num(input, "seconds")?, text("until")) {
        (Some(_), Some(_)) => {
            return Err(ToolError::Input(
                "give `seconds` or `until`, not both".into(),
            ));
        }
        // The ms saturate (`as`), and so does the sum: a wait so long it
        // does not fit is one until the last time there is.
        (Some(s), None) if s >= 0.0 => Some(now.saturating_add((s * 1000.0) as u64)),
        (Some(_), None) => {
            return Err(ToolError::Input("`seconds` is a number, 0 or more".into()));
        }
        (None, Some(t)) => match parse_rfc3339(t) {
            Some(at) => Some(at),
            None => {
                let why = format!("`until` is not an RFC 3339 time (2026-12-01T09:30:00Z): {t}");
                return Err(ToolError::Input(why));
            }
        },
        (None, None) => None,
    };
    if until.is_none() && event.is_none() {
        let why = "give `seconds`, `until` or `event`: something to wait for";
        return Err(ToolError::Input(why.into()));
    }
    Ok((until, event, reason.to_string()))
}

/// What a wait waits for: `until <time>, or for the event "deploy"`.
fn awaited(until: Option<u64>, event: Option<&str>) -> String {
    match (until.map(iso_utc), event) {
        (Some(t), Some(e)) => format!("until {t}, or for the event \"{e}\""),
        (Some(t), None) => format!("until {t}"),
        (None, Some(e)) => format!("for the event \"{e}\""),
        (None, None) => "for nothing".into(),
    }
}

/// What a wait says while it waits: `Waiting until <time>, or for the event
/// "deploy": the build.`
fn said(until: Option<u64>, event: Option<&str>, reason: &str) -> String {
    format!("Waiting {}: {reason}", awaited(until, event))
}

/// What a wait a newer haest ended says ([`WaitState::Newer`]): that it
/// ended, not why, and how to wait again for what may not have come.
fn ended_by_newer(until: Option<u64>, event: Option<&str>) -> String {
    format!(
        "The wait ended: a newer haest recorded what ended it, which this one cannot read. It \
         waited {}, and that may not have come. Call Wait again if you still need to wait for \
         it.",
        awaited(until, event)
    )
}

/// What a wait a message ended says: what it waited for has not come, and
/// how to wait for it again.
fn ended_early(until: Option<u64>, event: Option<&str>) -> String {
    let before = match (event, until.map(iso_utc)) {
        (Some(e), Some(t)) => format!(" before the event \"{e}\" came or {t}"),
        (Some(e), None) => format!(" before the event \"{e}\" came"),
        (None, Some(t)) => format!(" before {t}"),
        (None, None) => String::new(),
    };
    format!(
        "The wait ended early: a message came in{before}. Call Wait again if you still \
         need to wait for it."
    )
}

/// What a resumed run does with a Wait call, from its records at `now`.
fn resumed(states: &[WaitState], now: u64) -> ResumeCall {
    let Some((until, event, reason)) = states.iter().find_map(|s| match s {
        WaitState::Waiting {
            until,
            event,
            reason,
        } => Some((*until, event.clone(), reason.clone())),
        _ => None,
    }) else {
        // Cut off before it recorded its wait.
        return ResumeCall::Report;
    };
    // A wake this haest reads, wherever it is among the records; one a
    // newer haest recorded only when there is none.
    let known = states.iter().find_map(|s| match s {
        WaitState::Event { event, payload } => Some(match payload {
            Value::Null => format!("The event \"{event}\" came."),
            payload => format!("The event \"{event}\" came, with: {payload}"),
        }),
        WaitState::Message => Some(ended_early(until, event.as_deref())),
        WaitState::Waiting { .. } | WaitState::Newer => None,
    });
    let newer = || states.contains(&WaitState::Newer);
    let woke = known.or_else(|| newer().then(|| ended_by_newer(until, event.as_deref())));
    if let Some(text) = woke {
        return ResumeCall::Answer(ToolOutput::text(text));
    }
    match until {
        Some(at) if at <= now => {
            let late = now - at;
            let text = if late < 1000 {
                format!("The time came: {}.", iso_utc(at))
            } else {
                format!("The time came: {} ({} ago).", iso_utc(at), span(late))
            };
            ResumeCall::Answer(ToolOutput::text(text))
        }
        _ => ResumeCall::Answer(ToolOutput::waiting(said(until, event.as_deref(), &reason))),
    }
}

#[cfg(test)]
mod tests;
