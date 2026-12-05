//! [`Teller`]: how a session's updates reach the client.

use agent_client_protocol::{
    Client,
    v1::{
        ConnectionTo,
        schema::{
            ContentChunk, Notice, NoticeSeverity, SessionId, SessionNotification, SessionUpdate,
        },
    },
};
use haest_mods::approval_preview;
use haest_wire::Level;

use crate::state::ClientCaps;

/// One session's way to the client: the connection, the session's id, and
/// the optional updates the client takes.
#[derive(Debug, Clone)]
pub(crate) struct Teller {
    pub(crate) conn: ConnectionTo<Client>,
    pub(crate) session: SessionId,
    pub(crate) caps: ClientCaps,
}

impl Teller {
    /// `update` about `session` (this one, or a subagent's child session).
    pub(crate) fn send(&self, session: &SessionId, update: SessionUpdate) {
        // A client that has gone reads nothing more; the session ends with it.
        let _gone = self
            .conn
            .send_notification(SessionNotification::new(session.clone(), update));
    }

    /// `update` about this session.
    pub(crate) fn tell(&self, update: SessionUpdate) {
        self.send(&self.session, update);
    }

    /// A line for the human: a notice where the client takes them, else a
    /// warning or an error as a quoted part of the agent's message. An info
    /// line is left out there: what it says the client shows another way (a
    /// mode, a model), or it is not needed. `text` may say what a provider's
    /// error body or a mod wrote, so it is [`approval_preview`], as a call's
    /// title is.
    pub(crate) fn notice(&self, level: Level, text: &str) {
        self.notice_on(&self.session, level, text);
    }

    /// [`notice`](Self::notice) about `session` (this one, or a subagent's
    /// child session).
    pub(crate) fn notice_on(&self, session: &SessionId, level: Level, text: &str) {
        let text = approval_preview(text);
        let text = text.as_str();
        let severity = match level {
            Level::Warning => NoticeSeverity::Warning,
            Level::Error => NoticeSeverity::Error,
            // Info, and a level newer than this crate.
            _ => NoticeSeverity::Info,
        };
        if self.caps.notices {
            let notice = SessionUpdate::Notice(Notice::new(severity, text));
            return self.send(session, notice);
        }
        let label = match severity {
            NoticeSeverity::Warning => "Warning",
            NoticeSeverity::Error => "Error",
            _ => return,
        };
        let quoted: Vec<String> = text.lines().map(|l| format!("> {l}")).collect();
        let said = format!("\n\n> **{label}:**\n{}\n\n", quoted.join("\n"));
        self.send(session, agent_text(said));
    }
}

/// Text of the agent's message.
pub(crate) fn agent_text(text: impl Into<String>) -> SessionUpdate {
    SessionUpdate::AgentMessageChunk(ContentChunk::new(text.into().into()))
}

/// Reasoning of the agent's.
pub(crate) fn agent_thought(text: impl Into<String>) -> SessionUpdate {
    SessionUpdate::AgentThoughtChunk(ContentChunk::new(text.into().into()))
}

/// Text of the user's message (a loaded session's history).
pub(crate) fn user_text(text: impl Into<String>) -> SessionUpdate {
    SessionUpdate::UserMessageChunk(ContentChunk::new(text.into().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::telling;

    /// A notice may say what a provider's error body or a mod wrote: what
    /// could hide or reorder part of it, or push the rest out of sight,
    /// shows as its escape, as a notice and as the quoted warning a client
    /// without notices gets.
    #[tokio::test]
    async fn a_notice_shows_what_could_hide_part_of_it() {
        let text = format!(
            "quota \u{202e}gnorw{}: retry later",
            "\u{3164}".repeat(3000)
        );
        for notices in [true, false] {
            let caps = ClientCaps {
                notices,
                ..ClientCaps::default()
            };
            let told = telling(caps, async |tell| tell.notice(Level::Warning, &text)).await;
            let said = serde_json::to_string(&told[0].1).unwrap();
            assert!(!said.contains(['\u{202e}', '\u{3164}']), "{said}");
            assert!(said.contains(r"\\u{202e}gnorw"), "{said}");
            assert!(said.len() < 400, "{said}");
        }
    }
}
