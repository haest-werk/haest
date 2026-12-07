//! [`AcpPrompter`]: haest's approval asks as the client's
//! `session/request_permission`.

use std::{
    borrow::Cow,
    path::Path,
    sync::{Arc, OnceLock},
};

use agent_client_protocol::v1::schema::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    SessionId, SessionUpdate, ToolCall as AcpCall, ToolCallContent, ToolCallLocation,
    ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
};
use async_trait::async_trait;
use haest_mods::{
    ApprovalAnswer, ApprovalRequest, EXIT_PLAN_TOOL, Prompter, SHELL_TOOLS, approval_preview,
    approval_text,
};
use haest_session::Hub;

use crate::{
    state::{Announced, OnCall, Relay, subagent_session},
    tell::Teller,
    translate::titled,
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
}

/// The tool call an ask is shown on.
struct On<'t> {
    /// The call as the client holds it.
    call: OnCall,
    /// The call made for the ask, when it is one: nothing else tells it
    /// how it ends.
    made: Option<MadeCall<'t>>,
}

/// A call made for an ask, told how the ask ended when it drops
/// ([`ended`]): after the human's `answer`, or with none when the gate
/// gave the ask up.
struct MadeCall<'t> {
    tell: &'t Teller,
    /// The session it is on.
    session: SessionId,
    id: String,
    answer: Option<ApprovalAnswer>,
}

impl Drop for MadeCall<'_> {
    fn drop(&mut self) {
        let fields = ToolCallUpdateFields::new().status(ended(self.answer));
        let update = ToolCallUpdate::new(self.id.clone(), fields);
        (self.tell).send(&self.session, SessionUpdate::ToolCallUpdate(update));
    }
}

/// How a call made for an ask ends after the human's `answer`: completed
/// when they allowed it, which says the human allowed it, not that what it
/// held up ran well; failed when they denied it, or when no answer came
/// (the gate gave the ask up: a cancelled turn, a timeout).
fn ended(answer: Option<ApprovalAnswer>) -> ToolCallStatus {
    match answer {
        Some(ApprovalAnswer::Allow | ApprovalAnswer::AllowAlways) => ToolCallStatus::Completed,
        _ => ToolCallStatus::Failed,
    }
}

impl AcpPrompter {
    /// The tool call the ask is shown on: the call it holds up when the
    /// client knows it, in the session it is on (its subagent's own, for a
    /// client that takes subagents), else one made for the ask (a call of a
    /// subagent the client is not shown, a mod file's load, an ask
    /// [`Announced::ask`] does not trust on a call), on the session where
    /// the client shows the asking agent's calls.
    fn call_for<'t>(&self, tell: &'t Teller, req: &ApprovalRequest) -> On<'t> {
        if let Some(call) = self.announced.ask(&tell.session, req) {
            return On { call, made: None };
        }
        let session = match &req.subagent {
            Some(agent) if tell.caps.subagents => subagent_session(&tell.session, agent),
            _ => tell.session.clone(),
        };
        let new = made(made_id(), req);
        let call = OnCall {
            session: session.clone(),
            id: new.tool_call_id.to_string(),
            title: new.title.clone(),
            content: Vec::new(),
        };
        tell.send(&session, SessionUpdate::ToolCall(new));
        let made = MadeCall {
            tell,
            session,
            id: call.id.clone(),
            answer: None,
        };
        On {
            call,
            made: Some(made),
        }
    }
}

/// The id of a call made for an ask: one no call of its session has had.
/// session/load and session/resume open a session again under its id, in
/// this process or a later one, and the client may still hold the calls
/// made for asks before.
fn made_id() -> String {
    format!("approval-{}", uuid::Uuid::new_v4().simple())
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
        let On { call, mut made } = self.call_for(tell, req);
        let session = call.session.clone();
        let call = asked(call, req);
        let options = vec![
            PermissionOption::new(ALLOW, "Allow", PermissionOptionKind::AllowOnce),
            PermissionOption::new(ALWAYS, "Allow always", PermissionOptionKind::AllowAlways),
            PermissionOption::new(DENY, "Deny", PermissionOptionKind::RejectOnce),
        ];
        let ask = RequestPermissionRequest::new(session, call, options);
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
            made.answer = Some(answer);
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
/// path), as every call's title is ([`titled`]: as Markdown that draws as
/// written but for a shell's). An ask whose tool's name is the absolute path of a
/// file, a mod file's load, is located at that file, so the editor can
/// open what the human lets run; the unload of a deleted one is not, as
/// there is no file to open. A location is the real path, which the
/// editor draws its own way, so a path with anything to escape in it is
/// not located: its title names it.
fn made(id: String, req: &ApprovalRequest) -> AcpCall {
    let shell = shell(req);
    let kind = if shell {
        ToolKind::Execute
    } else {
        ToolKind::Other
    };
    let title = match req.input_preview.as_str() {
        command if shell && !command.is_empty() => command,
        _ => req.tool_name.as_str(),
    };
    let call = AcpCall::new(id, titled(title, kind))
        .kind(kind)
        .status(ToolCallStatus::Pending);
    let file = Path::new(&req.tool_name);
    let plain = matches!(approval_text(&req.tool_name), Cow::Borrowed(_));
    if file.is_absolute() && plain && file.is_file() {
        call.locations(vec![ToolCallLocation::new(file)])
    } else {
        call
    }
}

/// The ask on `call` as the dialog shows it: what the client holds of the
/// call (an edit's diff), else `req`'s preview where the call's title
/// is not it (a mod file's content, a plan, a command a mod rewrote after
/// the model wrote it: the gate judges the command that runs); then why
/// `req` asks. The protocol's update replaces a call's whole content, so
/// what the call held is said again as the client was told it: a diff is
/// the file's own text, unescaped, and the model's, not a mod's rewrite
/// (docs/limitations.md). Every text the dialog shows is
/// [`approval_preview`]: a Markdown renderer folds a run of spaces, never
/// one of escapes, so what draws blank is counted before it is escaped. A
/// client renders a text block as Markdown (the schema: "Clients SHOULD
/// render this text as Markdown"), so why it asks, and a preview other
/// than a plan, go as a code block: it keeps every space, does not wrap,
/// and draws an HTML comment or a link reference definition as written (a
/// mod writes the description, and `ls <!-- && rm -rf ~ -->` would show
/// as `ls`). A plan is Markdown, and stays it.
fn asked(call: OnCall, req: &ApprovalRequest) -> ToolCallUpdate {
    let OnCall {
        id,
        title,
        content: mut held,
        ..
    } = call;
    let preview = &req.input_preview;
    if held.is_empty() && !preview.is_empty() {
        let preview = Some(approval_preview(preview));
        let preview = match req.tool_name.as_str() {
            EXIT_PLAN_TOOL => preview,
            _ => preview.filter(|p| *p != title).map(|p| code_block(&p)),
        };
        held.extend(preview.map(ToolCallContent::from));
    }
    let why = code_block(&approval_preview(&req.description));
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
