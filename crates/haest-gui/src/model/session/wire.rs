//! One wire frame's change to a session: asks, notices and subagents.

use haest::mods::__private::{
    shown::whole_command,
    text::{command_beside, command_under},
};
use haest::mods::approval_preview;
use haest::session::Frame;
use haest::wire::{Answer, Answerer, AskKind, Level, Outbound};

use super::{
    super::{
        agents::MAIN,
        stream::{AgentPhase, NoticeLevel},
    },
    Ask, AskId, SessionModel,
};

impl SessionModel {
    pub(super) fn wire(&mut self, agent: &str, w: &Outbound, frame: &Frame) {
        match w {
            Outbound::Notice { level, text } => {
                // The subagent's own row and the Agents tab say this already.
                // Anything else may be a provider's error body or a mod's
                // words.
                if !is_subagent_count(text) {
                    self.stream_mut(agent).notice(notice_level(*level), text);
                }
            }
            // The terminal's side of an approval ask: the same ask, which
            // either side may answer.
            Outbound::Ask(q) => {
                if let Some(n) = q.approval {
                    if let Some(a) = self.asks.iter_mut().find(|a| a.id == AskId::Approval(n)) {
                        a.at_terminal = true;
                    }
                    return;
                }
                let text = approval_preview(&q.text);
                let line = format!("Asked on its own terminal: {}", text.trim());
                self.asks.push(Ask {
                    id: AskId::Terminal(frame.seq),
                    tool_name: String::new(),
                    tool_call_id: None,
                    agent: MAIN.into(),
                    description: text,
                    preview: String::new(),
                    key: None,
                    arrived_ts: frame.ts,
                    at_terminal: true,
                    kind: q.kind,
                    answering: None,
                });
                self.stream_mut(agent).notice(ask_level(q.kind), line);
            }
            Outbound::Status(now) => {
                self.state = now.state;
                self.session = now.session.clone();
                self.model = now.model_spec.clone();
                self.effort = now.effort.clone();
                self.usd = now.usd;
                self.usd_estimated = now.usd_estimated;
                self.queued = now.queued;
                self.inputs = now.inputs;
                self.messages = now.messages;
            }
            Outbound::ApprovalAsk(a) => {
                let tool_name = approval_preview(&a.tool_name);
                let description = approval_preview(&a.description);
                let line = format!("{tool_name} asks for approval: {description}");
                let on = self.lines_on(a.subagent.as_deref(), agent);
                self.asks.push(Ask {
                    id: AskId::Approval(a.ask),
                    tool_name,
                    tool_call_id: a.tool_call_id.clone(),
                    // A haest of 0.11.1 or older names no subagent.
                    agent: a.subagent.clone().unwrap_or_else(|| MAIN.into()),
                    description,
                    // The panel's box is short: padding is counted, so it
                    // never pushes the part that runs below the fold.
                    preview: approval_preview(&a.preview),
                    key: a.key.as_deref().map(approval_preview),
                    arrived_ts: frame.ts,
                    at_terminal: false,
                    kind: AskKind::Permission,
                    answering: None,
                });
                self.stream_mut(&on).notice(NoticeLevel::Warning, line);
            }
            Outbound::ApprovalWithdrawn { ask } => {
                let id = AskId::Approval(*ask);
                let on = self.asked_on(id, agent);
                self.asks.retain(|a| a.id != id);
                let line = format!("Approval ask {ask} withdrawn");
                self.stream_mut(&on).notice(NoticeLevel::Info, line);
            }
            Outbound::ApprovalAnswered { ask, answer, by } => {
                let id = AskId::Approval(*ask);
                let on = self.asked_on(id, agent);
                let mine = self.asks.iter().find(|a| a.id == id);
                let sent = mine.is_some_and(|a| a.answering.is_some());
                let tool =
                    mine.map_or_else(|| format!("Approval ask {ask}"), |a| a.tool_name.clone());
                self.asks.retain(|a| a.id != id);
                let who = match by {
                    Answerer::Terminal => "at its terminal",
                    _ if sent => "here",
                    _ => "by another program",
                };
                let line = format!("{tool}: {} {who}", answered_word(*answer));
                self.stream_mut(&on).notice(NoticeLevel::Info, line);
            }
            Outbound::ApprovalAuto(a) => {
                let (tool, what) = (
                    approval_preview(&a.tool_name),
                    approval_preview(&a.description),
                );
                // The command it runs, as its ask's panel showed it,
                // numbered where a line would wrap, as at the terminal.
                let command = command_beside(&a.preview, &a.description).map(whole_command);
                let said = format!("{tool}: allowed by an earlier always ({what})");
                let line = command_under(said, command.as_ref());
                let on = self.lines_on(a.subagent.as_deref(), agent);
                self.stream_mut(&on).notice(NoticeLevel::Info, line);
            }
            Outbound::SubagentStarted(s) => {
                let (name, description) = (&s.name, &s.description);
                self.tree
                    .started(agent, name, &s.parent, description, frame.ts);
                let parent_id = self
                    .tree
                    .get(agent)
                    .and_then(|n| n.parent.clone())
                    .unwrap_or_else(|| MAIN.into());
                self.stream_mut(agent);
                self.timeline_mut(agent);
                self.stream_mut(&parent_id)
                    .agent(agent, name, description, AgentPhase::Started);
            }
            Outbound::SubagentStopped { ok } => {
                self.tree.stopped(agent, *ok, frame.ts);
                let (name, description, parent_id) = match self.tree.get(agent) {
                    Some(n) => (
                        n.name.clone(),
                        n.description.clone(),
                        n.parent.clone().unwrap_or_else(|| MAIN.into()),
                    ),
                    None => (agent.to_string(), String::new(), MAIN.into()),
                };
                let phase = if *ok {
                    AgentPhase::Finished
                } else {
                    AgentPhase::StoppedEarly
                };
                self.stream_mut(&parent_id)
                    .agent(agent, &name, &description, phase);
            }
            _ => {}
        }
    }

    /// The stream a line about a call goes in: that of `subagent`, whose
    /// call it is, when this window has its stream; else `agent`'s, the
    /// frame's (main: asks are told on main's path).
    fn lines_on(&self, subagent: Option<&str>, agent: &str) -> String {
        let theirs = subagent.filter(|id| self.streams.contains_key(*id));
        theirs.unwrap_or(agent).to_owned()
    }

    /// [`lines_on`](Self::lines_on) for the ask `id` still waiting: its
    /// agent's stream, by what its own frame named.
    fn asked_on(&self, id: AskId, agent: &str) -> String {
        let ask = self.asks.iter().find(|a| a.id == id);
        self.lines_on(ask.map(|a| a.agent.as_str()), agent)
    }
}

/// How a notice at `level` shows in the stream.
fn notice_level(level: Level) -> NoticeLevel {
    match level {
        Level::Warning => NoticeLevel::Warning,
        Level::Error => NoticeLevel::Error,
        _ => NoticeLevel::Info,
    }
}

/// How a terminal's question of `kind` shows in the stream: one that warns
/// (an approval) as a warning, as its terminal draws it; a question that
/// warns of nothing as plain information.
fn ask_level(kind: AskKind) -> NoticeLevel {
    if kind.warns() {
        NoticeLevel::Warning
    } else {
        NoticeLevel::Info
    }
}

/// `answer` as a past tense: "allowed", "allowed always", "denied"; an
/// answer a newer haest added (None), which may let the call run, as no
/// more than "answered".
fn answered_word(answer: Option<Answer>) -> &'static str {
    match answer {
        Some(Answer::Allow) => "allowed",
        Some(Answer::Always) => "allowed always",
        Some(Answer::Deny) => "denied",
        _ => "answered",
    }
}

/// haest's `Subagents running: N` notice.
fn is_subagent_count(text: &str) -> bool {
    text.strip_prefix("Subagents running: ")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}
