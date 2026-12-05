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
    /// The tool call the ask is shown on, and the content the client holds
    /// of it: the call it holds up when the client knows it, else one made
    /// for the ask (a call of a subagent the client is not shown, a mod
    /// file's load).
    fn call_for(&self, tell: &Teller, req: &ApprovalRequest) -> (String, Vec<ToolCallContent>) {
        if let Some(id) = &req.tool_use_id
            && let Some(held) = self.announced.held(id)
        {
            return (id.clone(), held);
        }
        let n = self.unnamed.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("approval-{n}");
        tell.tell(SessionUpdate::ToolCall(made(id.clone(), req)));
        (id, Vec::new())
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
        let (id, held) = self.call_for(tell, req);
        let call = asked(id, held, req);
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

/// Whether `req` is about a shell's command: a call of it is titled with
/// the command.
fn shell(req: &ApprovalRequest) -> bool {
    SHELL_TOOLS.contains(&req.tool_name.as_str())
}

/// The call `id` made for `req`, titled with its command whole when it is
/// a shell's (it is what runs), else with its tool's name (a mod file's
/// path), as [`approval_text`].
fn made(id: String, req: &ApprovalRequest) -> AcpCall {
    let (kind, title) = match req.input_preview.as_str() {
        command if shell(req) && !command.is_empty() => (ToolKind::Execute, command),
        _ if shell(req) => (ToolKind::Execute, req.tool_name.as_str()),
        _ => (ToolKind::Other, req.tool_name.as_str()),
    };
    AcpCall::new(id, approval_text(title))
        .kind(kind)
        .status(ToolCallStatus::Pending)
}

/// The ask on call `id` as the dialog shows it: what the client `held` of
/// the call (an edit's diff), else `req`'s preview where the call does not
/// show it as its title (a mod file's content, a plan); then why `req`
/// asks. Every word as [`approval_text`]. The protocol's update replaces a
/// call's whole content, so what the call held is said again.
fn asked(id: String, mut held: Vec<ToolCallContent>, req: &ApprovalRequest) -> ToolCallUpdate {
    let text = |t: &str| ToolCallContent::from(approval_text(t).into_owned());
    if held.is_empty() && !shell(req) && !req.input_preview.is_empty() {
        held.push(text(&req.input_preview));
    }
    held.push(text(&req.description));
    ToolCallUpdate::new(id, ToolCallUpdateFields::new().content(held))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use haest_core::ToolCall;
    use serde_json::json;

    use super::*;
    use crate::translate::new_call;

    /// Call `call-1` of the tool `name` of haest's `kind`, as the client is
    /// told it before it runs.
    fn told(name: &str, kind: &str, input: serde_json::Value) -> AcpCall {
        let call = ToolCall {
            id: "call-1".into(),
            name: name.into(),
            input: input.as_object().unwrap().clone(),
        };
        new_call(&call, kind, Path::new("/w"), ToolCallStatus::Pending)
    }

    /// A Write of `content` to `notes.txt`: its diff is its content.
    fn a_write(content: &str) -> AcpCall {
        let input = json!({"file_path": "notes.txt", "content": content});
        told("Write", "file.write", input)
    }

    /// The text blocks of `call`'s content.
    fn texts(call: &AcpCall) -> Vec<String> {
        let text = |c: &ToolCallContent| match c {
            ToolCallContent::Content(c) => serde_json::to_value(&c.content).ok(),
            _ => None,
        };
        let texts = call.content.iter().filter_map(text);
        texts
            .filter_map(|t| t["text"].as_str().map(str::to_string))
            .collect()
    }

    /// The call the client holds once an ask on it is applied, as the
    /// protocol's own merge applies an update.
    fn shown(mut call: AcpCall, req: &ApprovalRequest) -> AcpCall {
        let ask = asked(call.tool_call_id.to_string(), call.content.clone(), req);
        call.update(ask.fields);
        call
    }

    /// An ask on an edit or a write leaves the diff the human judges it
    /// by in the dialog, and says why it asks beside it: the protocol's
    /// update replaces the call's whole content, so the ask carries both.
    #[test]
    fn an_ask_on_a_write_keeps_its_diff_in_the_dialog() {
        let write = a_write("the new notes");
        let diff = write.content.clone();
        assert!(matches!(diff[..], [ToolCallContent::Diff(_)]), "{diff:?}");
        let req = ApprovalRequest::new("Write", "the gate asks before a write")
            .with_tool_use_id("call-1");
        let dialog = shown(write, &req);
        assert_eq!(dialog.content[..1], diff[..], "the diff is gone");
        assert!(texts(&dialog).iter().any(|t| t.contains("the gate asks")));
    }

    /// An ask on a call that shows none of its input (a plan to carry out,
    /// told only as its raw input) shows the ask's preview, what the human
    /// reads to decide, before why it asks.
    #[test]
    fn an_ask_on_a_call_that_shows_no_input_shows_its_preview() {
        let plan = "1. write the tests\n2. fix the bug";
        let call = told("ExitPlanMode", "plan.exit", json!({"plan": plan}));
        assert!(call.content.is_empty(), "{call:?}");
        let req = ApprovalRequest::new("ExitPlanMode", "leave plan mode?")
            .with_input_preview(plan)
            .with_tool_use_id("call-1");
        let dialog = shown(call, &req);
        assert_eq!(texts(&dialog), [plan, "leave plan mode?"], "{dialog:?}");
    }

    /// An ask on a call that holds nothing (a command) shows why it asks.
    #[test]
    fn an_ask_on_a_command_shows_why_it_asks() {
        let req = ApprovalRequest::new("Bash", "the gate asks before a command")
            .with_input_preview("make");
        let call = made("approval-1".into(), &req);
        let dialog = shown(call, &req);
        assert_eq!(dialog.title, "make", "a command is its call's title");
        assert_eq!(dialog.kind, ToolKind::Execute);
        assert_eq!(texts(&dialog), ["the gate asks before a command"]);
    }

    /// An ask to load a mod file names the file the human lets run: the
    /// call made for it is titled with its path, the tool's name, and the
    /// file's content, all of it, is that call's content.
    #[test]
    fn an_ask_to_load_a_mod_file_names_the_file() {
        let code = "export default function (haest) {\n  haest.notice('hi')\n}\n";
        let req = ApprovalRequest::new("/home/me/.config/haest/mods/fresh.js", "load it?")
            .with_input_preview(code)
            .with_key(code);
        let dialog = shown(made("approval-1".into(), &req), &req);
        assert_eq!(dialog.title, "/home/me/.config/haest/mods/fresh.js");
        assert!(texts(&dialog).iter().any(|t| t == code), "{dialog:?}");
        assert!(texts(&dialog).iter().any(|t| t == "load it?"), "{dialog:?}");
    }

    /// What the client is shown, as JSON, holds none of `chars` raw and
    /// each as its escape.
    fn shows_as_escapes(shown: &str, chars: &[char]) {
        for c in chars {
            let escape = c.escape_unicode().to_string();
            assert!(!shown.contains(*c), "{escape} raw in {shown:?}");
            assert!(shown.contains(&escape[1..]), "{escape} in {shown}");
        }
    }

    /// The permission dialog hides nothing of what the human allows: in a
    /// call made for the ask (titled with its command or its tool's name,
    /// holding its preview) and in why it asks, a bidi override and a
    /// character that draws blank show as their escapes.
    #[test]
    fn the_dialogs_text_shows_what_could_hide_part_of_it() {
        let pad = "\u{3164}".repeat(40);
        let hidden = ['\u{202e}', '\u{3164}'];
        let tricky = format!("rm -rf build #\u{202e}{pad}");
        let load = ApprovalRequest::new(
            format!("/work/.haest/mods/\u{202e}sj.ydit{pad}"),
            format!("load the changed mod file \u{202e}{pad}"),
        )
        .with_input_preview(tricky.clone());
        let command = ApprovalRequest::new("Bash", "run it").with_input_preview(tricky);
        for req in [load, command] {
            let dialog = shown(made("approval-1".into(), &req), &req);
            let dialog = serde_json::to_string(&dialog).unwrap();
            shows_as_escapes(&dialog, &hidden);
        }
    }
}
