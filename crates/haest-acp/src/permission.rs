//! [`AcpPrompter`]: haest's approval asks as the client's
//! `session/request_permission`.

use std::{
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    SessionId, SessionUpdate, ToolCall as AcpCall, ToolCallContent, ToolCallLocation,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use async_trait::async_trait;
use haest_mods::{
    ApprovalAnswer, ApprovalRequest, EXIT_PLAN_TOOL, Prompter, SHELL_TOOLS, approval_text,
};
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

/// The tool call an ask is shown on.
struct On {
    /// The session the client holds the call in.
    session: SessionId,
    id: String,
    /// The call's content as the client holds it.
    held: Vec<ToolCallContent>,
    /// It was made for the ask: nothing else tells it how it ends.
    made: bool,
}

/// A call made for an ask, which `tell` tells how the ask ended once it is
/// over: failed, unless the human allowed it. Dropped before an answer
/// (the gate gave the ask up: a cancelled turn, a timeout), it is told
/// failed too.
struct MadeCall<F: FnMut(SessionUpdate)> {
    id: String,
    ended: ToolCallStatus,
    tell: F,
}

impl<F: FnMut(SessionUpdate)> MadeCall<F> {
    fn new(id: String, tell: F) -> Self {
        let ended = ToolCallStatus::Failed;
        Self { id, ended, tell }
    }

    /// The human answered the ask: allowed, the call completed.
    fn answered(&mut self, answer: ApprovalAnswer) {
        if matches!(answer, ApprovalAnswer::Allow | ApprovalAnswer::AllowAlways) {
            self.ended = ToolCallStatus::Completed;
        }
    }
}

impl<F: FnMut(SessionUpdate)> Drop for MadeCall<F> {
    fn drop(&mut self) {
        let fields = ToolCallUpdateFields::new().status(self.ended);
        let ended = ToolCallUpdate::new(self.id.clone(), fields);
        (self.tell)(SessionUpdate::ToolCallUpdate(ended));
    }
}

impl AcpPrompter {
    /// The tool call the ask is shown on: the call it holds up when the
    /// client knows it, in the session it is on (a subagent's own, for a
    /// client that takes subagents), else one made for the ask on this
    /// session (a call of a subagent the client is not shown, a mod file's
    /// load).
    fn call_for(&self, tell: &Teller, req: &ApprovalRequest) -> On {
        if let Some(id) = &req.tool_use_id
            && let Some((session, held)) = self.announced.ask(id)
        {
            let id = id.clone();
            let made = false;
            return On {
                session,
                id,
                held,
                made,
            };
        }
        let n = self.unnamed.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("approval-{n}");
        tell.tell(SessionUpdate::ToolCall(made(id.clone(), req)));
        let session = tell.session.clone();
        let (held, made) = (Vec::new(), true);
        On {
            session,
            id,
            held,
            made,
        }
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
        let on = self.call_for(tell, req);
        let mut made = on
            .made
            .then(|| MadeCall::new(on.id.clone(), |update| tell.tell(update)));
        let call = asked(on.id, on.held, req);
        let options = vec![
            PermissionOption::new(ALLOW, "Allow", PermissionOptionKind::AllowOnce),
            PermissionOption::new(ALWAYS, "Allow always", PermissionOptionKind::AllowAlways),
            PermissionOption::new(DENY, "Deny", PermissionOptionKind::RejectOnce),
        ];
        let ask = RequestPermissionRequest::new(on.session, call, options);
        // Dropped unanswered (the gate gave up), the request is withdrawn.
        let answer = tell.conn.send_request(ask).block_task().await;
        let answer = match answer.map(|a| a.outcome) {
            Ok(RequestPermissionOutcome::Selected(picked)) => match &*picked.option_id.0 {
                ALLOW => ApprovalAnswer::Allow,
                ALWAYS => ApprovalAnswer::AllowAlways,
                _ => ApprovalAnswer::Deny,
            },
            // Cancelled (the client's turn was cancelled), an outcome newer
            // than this crate, or no answer: it fails closed.
            _ => ApprovalAnswer::Deny,
        };
        if let Some(made) = &mut made {
            made.answered(answer);
        }
        answer
    }

    /// An ask an earlier ALWAYS answered: an `approval_auto` frame, so the
    /// record of what ran stays complete (the client is told it as a line).
    fn auto_approved(&self, req: &ApprovalRequest) {
        self.hub.auto_approved(req);
    }
}

/// Whether `req` is about a shell's command: a call of it is titled with
/// the command.
fn shell(req: &ApprovalRequest) -> bool {
    SHELL_TOOLS.contains(&req.tool_name.as_str())
}

/// The call `id` made for `req`, titled with its command whole when it is
/// a shell's (it is what runs), else with its tool's name (a mod file's
/// path), as [`approval_text`]. An ask whose tool's name is an absolute
/// path, a mod file's load, is located at that file, so the editor can
/// open what the human lets run. A location is the real path, which the
/// editor draws its own way, so a path with anything to escape in it is
/// not located: its title names it.
fn made(id: String, req: &ApprovalRequest) -> AcpCall {
    let shell = shell(req);
    let (kind, title) = match req.input_preview.as_str() {
        command if shell && !command.is_empty() => (ToolKind::Execute, command),
        _ if shell => (ToolKind::Execute, req.tool_name.as_str()),
        _ => (ToolKind::Other, req.tool_name.as_str()),
    };
    let call = AcpCall::new(id, approval_text(title))
        .kind(kind)
        .status(ToolCallStatus::Pending);
    let file = Path::new(&req.tool_name);
    let plain = approval_text(&req.tool_name) == req.tool_name.as_str();
    if file.is_absolute() && plain && !shell {
        call.locations(vec![ToolCallLocation::new(file)])
    } else {
        call
    }
}

/// The ask on call `id` as the dialog shows it: what the client `held` of
/// the call (an edit's diff), else `req`'s preview where the call does not
/// show it as its title (a mod file's content, a plan); then why `req`
/// asks. The protocol's update replaces a call's whole content, so what
/// the call held is said again as the client was told it: a diff is the
/// file's own text, unescaped (docs/limitations.md). The preview and why
/// it asks are [`approval_text`]. A client renders a text block as
/// Markdown (the schema: "Clients SHOULD render this text as Markdown"),
/// so a preview other than a plan, which is Markdown, goes as a code
/// block, shown as written.
fn asked(id: String, mut held: Vec<ToolCallContent>, req: &ApprovalRequest) -> ToolCallUpdate {
    if held.is_empty() && !shell(req) && !req.input_preview.is_empty() {
        let preview = approval_text(&req.input_preview);
        let shown = match req.tool_name.as_str() {
            EXIT_PLAN_TOOL => preview.into_owned(),
            _ => code_block(&preview),
        };
        held.push(ToolCallContent::from(shown));
    }
    let why = approval_text(&req.description).into_owned();
    held.push(ToolCallContent::from(why));
    ToolCallUpdate::new(id, ToolCallUpdateFields::new().content(held))
}

/// `text` as a Markdown code block, shown as written: fenced with one
/// backtick more than its longest run of them, and three at least.
fn code_block(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let text = text.strip_suffix('\n').unwrap_or(text);
    format!("{fence}\n{text}\n{fence}")
}

#[cfg(test)]
mod tests;
