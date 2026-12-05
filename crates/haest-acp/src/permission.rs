//! [`AcpPrompter`]: haest's approval asks as the client's
//! `session/request_permission`.

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
};

use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    SessionUpdate, ToolCall as AcpCall, ToolCallContent, ToolCallStatus, ToolCallUpdate,
    ToolCallUpdateFields, ToolKind,
};
use async_trait::async_trait;
use haest_mods::{ApprovalAnswer, ApprovalRequest, Prompter, SHELL_TOOLS, approval_text};
use haest_session::Hub;

use crate::{
    state::{Announced, Relay},
    tell::Teller,
};

/// The option that allows the call.
const ALLOW: &str = "allow";
/// The option that allows it and every later call with the same tool and key.
const ALWAYS: &str = "always";
/// The option that refuses it.
const DENY: &str = "deny";

/// Approval asks put to the client: each is a `session/request_permission`
/// on the tool call it holds up, with allow, allow always and deny.
///
/// haest-mods' gate keeps the rules (an ALWAYS covers the same tool and key;
/// an ask nobody answers is a deny after its timeout). When the gate gives
/// up on an ask (the turn was cancelled, the ask timed out) it drops the
/// prompt's future, and the request is withdrawn with `$/cancel_request`.
pub(crate) struct AcpPrompter {
    /// The session, once it is built: the prompter is made before.
    pub(crate) tell: Arc<OnceLock<Teller>>,
    /// The session's stream, to tell the client what it holds first.
    pub(crate) hub: Hub,
    pub(crate) relay: Relay,
    pub(crate) announced: Announced,
    /// Asks on a call the client was not told of, so far.
    pub(crate) unnamed: AtomicU64,
}

impl AcpPrompter {
    /// The tool call the ask is shown on: the call it holds up when the
    /// client knows it, else one made for the ask (a call of a subagent the
    /// client is not shown).
    fn call_for(&self, tell: &Teller, req: &ApprovalRequest) -> String {
        if let Some(id) = &req.tool_use_id
            && self.announced.contains(id)
        {
            return id.clone();
        }
        let n = self.unnamed.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("approval-{n}");
        let kind = if SHELL_TOOLS.contains(&req.tool_name.as_str()) {
            ToolKind::Execute
        } else {
            ToolKind::Other
        };
        let call = AcpCall::new(id.clone(), title(req))
            .kind(kind)
            .status(ToolCallStatus::Pending);
        tell.tell(SessionUpdate::ToolCall(call));
        id
    }
}

#[async_trait]
impl Prompter for AcpPrompter {
    async fn prompt(&self, req: &ApprovalRequest) -> ApprovalAnswer {
        let Some(tell) = self.tell.get() else {
            return ApprovalAnswer::Deny;
        };
        // Everything the stream holds is told first, so the client has the
        // call this ask holds up.
        self.relay.reached(self.hub.last_seq()).await;
        let id = self.call_for(tell, req);
        let call = ToolCallUpdate::new(id, ToolCallUpdateFields::new().content(vec![why(req)]));
        let options = vec![
            PermissionOption::new(ALLOW, "Allow", PermissionOptionKind::AllowOnce),
            PermissionOption::new(ALWAYS, "Allow always", PermissionOptionKind::AllowAlways),
            PermissionOption::new(DENY, "Deny", PermissionOptionKind::RejectOnce),
        ];
        let ask = RequestPermissionRequest::new(tell.session.clone(), call, options);
        // Dropped unanswered (the gate gave up), the request is withdrawn.
        let answer = tell.conn.send_request(ask).block_task().await;
        match answer.map(|a| a.outcome) {
            Ok(RequestPermissionOutcome::Selected(picked)) => match &*picked.option_id.0 {
                ALLOW => ApprovalAnswer::Allow,
                ALWAYS => ApprovalAnswer::AllowAlways,
                _ => ApprovalAnswer::Deny,
            },
            // Cancelled (the client's turn was cancelled), an outcome newer
            // than this crate, or no answer: it fails closed.
            _ => ApprovalAnswer::Deny,
        }
    }

    /// An ask an earlier ALWAYS answered: an `approval_auto` frame, so the
    /// record of what ran stays complete (the client is told it as a line).
    fn auto_approved(&self, req: &ApprovalRequest) {
        self.hub.auto_approved(req);
    }
}

/// The title of a call made for `req`: its preview (a command whole), else
/// its tool's name, as [`approval_text`].
fn title(req: &ApprovalRequest) -> String {
    let said = match req.input_preview.as_str() {
        "" => &req.tool_name,
        preview => preview,
    };
    approval_text(said).into_owned()
}

/// Why `req` asks: its description as [`approval_text`], the content of
/// the call it holds up.
fn why(req: &ApprovalRequest) -> ToolCallContent {
    ToolCallContent::from(approval_text(&req.description).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the client is shown, as JSON, holds none of `chars` raw and
    /// each as its escape.
    fn shows_as_escapes(shown: &str, chars: &[char]) {
        for c in chars {
            let escape = c.escape_unicode().to_string();
            assert!(!shown.contains(*c), "{escape} raw in {shown:?}");
            assert!(shown.contains(&escape[1..]), "{escape} in {shown}");
        }
    }

    /// The permission dialog hides nothing of what the human allows: in the
    /// title of a call made for the ask (its command, else its tool's name)
    /// and in why it asks, a bidi override and a character that draws blank
    /// show as their escapes.
    #[test]
    fn the_dialogs_text_shows_what_could_hide_part_of_it() {
        let pad = "\u{3164}".repeat(40);
        let hidden = ['\u{202e}', '\u{3164}'];
        let req = ApprovalRequest::new(
            format!("/work/.haest/mods/\u{202e}sj.ydit{pad}"),
            format!("load the changed mod file \u{202e}{pad}"),
        );
        shows_as_escapes(&title(&req), &hidden);
        let why = serde_json::to_string(&why(&req)).unwrap();
        shows_as_escapes(&why, &hidden);
        let command = req.with_input_preview(format!("rm -rf build #\u{202e}{pad}"));
        shows_as_escapes(&title(&command), &hidden);
    }
}
