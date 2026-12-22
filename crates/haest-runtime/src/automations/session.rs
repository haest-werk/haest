//! `on: session`: what happens in the conversation itself.

use haest_automations::EventKind;
use haest_core::{LoopEvent, compaction::CompactionResult};
use haest_tools::SubagentEvent;
use serde_json::{Map, Value, json};

use super::Automations;

/// Its name under `on`.
pub(super) const SESSION: &str = "session";

/// The most of a text inside a call's input a rule reads.
const MOST: usize = 2000;

/// What it tells, and what a rule reads of each.
pub(super) fn events() -> EventKind {
    EventKind::new()
        .types(["turn.end", "tool.after", "subagent.end", "compacted"])
        .fields([
            "ok",
            "error",
            "seconds",
            "usd",
            "total_usd",
            "tokens",
            "window",
            "tool",
            "input",
            "text",
            "agent",
        ])
}

/// How a turn of main's ended.
pub(crate) struct TurnSaid<'a> {
    pub(crate) error: Option<&'a str>,
    /// What the next call sends, and what the model takes.
    pub(crate) tokens: u64,
    pub(crate) window: Option<u64>,
}

impl Automations {
    /// An event of the conversation. One a rule's own prompt or agent led to
    /// does not wake that rule (`max-chain`).
    fn say(&self, kind: &str, data: Value, chain: Vec<String>) {
        let Value::Object(data) = data else { return };
        self.runner.emit(SESSION, kind, data, chain);
    }

    /// Something in main's turn.
    pub(crate) fn heard(&self, event: &LoopEvent) {
        let LoopEvent::ToolResult {
            call,
            message,
            duration_ms,
            ..
        } = event
        else {
            return;
        };
        if self.runner.rules().is_empty() {
            return;
        }
        let input = Value::Object(call.input.clone());
        self.say(
            "tool.after",
            json!({
                "tool": call.name,
                "input": shortened(input),
                "ok": !message.is_error,
                "text": message.content,
                "seconds": seconds(*duration_ms),
            }),
            self.runner.program().turns_chain(),
        );
    }

    /// Main's turn ended.
    pub(crate) fn turn_over(&self, said: &TurnSaid<'_>) {
        let glue = self.runner.program();
        let (usd, length) = glue.turn_so_far();
        self.say(
            "turn.end",
            json!({
                "ok": said.error.is_none(),
                "error": said.error,
                "seconds": length.as_secs(),
                "usd": usd,
                "total_usd": glue.total_usd(),
                "tokens": said.tokens,
                "window": said.window,
            }),
            glue.turns_chain(),
        );
        glue.turn_over();
    }

    /// Main's context was compacted.
    pub(crate) fn compacted(&self, result: &CompactionResult) {
        self.say(
            "compacted",
            json!({ "ok": true, "tokens": result.context_after }),
            self.runner.program().turns_chain(),
        );
    }
}

/// Subagents, as the hub's parent hears of them: it is the hub's, and the
/// rules hold the hub, so it holds them weakly.
#[derive(Clone)]
pub(crate) struct AgentEnds(pub(super) haest_automations::WeakRunner<super::Glue>);

impl AgentEnds {
    pub(crate) fn heard(&self, id: &str, event: &SubagentEvent) {
        let Some(runner) = self.0.upgrade() else {
            return;
        };
        match event {
            SubagentEvent::Started { name, parent, .. } => {
                runner.program().agent_began(id, name, parent);
            }
            SubagentEvent::Stopped { ok, .. } => {
                if let Some((name, chain)) = runner.program().agent_ended(id) {
                    let data = [("agent".into(), name.into()), ("ok".into(), (*ok).into())];
                    runner.emit(SESSION, "subagent.end", data.into_iter().collect(), chain);
                }
            }
            _ => {}
        }
    }
}

fn seconds(ms: u64) -> f64 {
    ms as f64 / 1000.0
}

/// `value` with each long text in it cut.
fn shortened(value: Value) -> Value {
    match value {
        Value::String(text) => match text.char_indices().nth(MOST) {
            Some((at, _)) => text[..at].into(),
            None => text.into(),
        },
        Value::Array(all) => all.into_iter().map(shortened).collect(),
        Value::Object(all) => (all.into_iter())
            .map(|(name, value)| (name, shortened(value)))
            .collect::<Map<_, _>>()
            .into(),
        other => other,
    }
}
