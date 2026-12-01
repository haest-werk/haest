//! A typed answer ([`SpawnInput::schema`](super::SpawnInput::schema), the
//! Agent tool's `schema` from a program): the subagent's brief asks it to
//! end with one JSON value that matches the schema; when its answer does
//! not, it is told what is wrong and answers again, at most
//! [`SCHEMA_RETRIES`] times, in the same turn; the value its last answer
//! holds is the call's result, or the call fails with why it is not.
//!
//! The answer is held to haest-core's one schema check, read strictly
//! (`fit_value`).

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use haest_core::{
    __private::fit_value,
    Agent, AgentHooks, AgentHooksRef, AssistantMessage, BoxError, StopReason, TurnOutcome,
    compaction::CompactionResult,
    messages::{MediaPart, Message},
    provider::Effort,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// How many times a subagent whose answer does not match its schema is
/// told why and asked again, in its turn.
pub const SCHEMA_RETRIES: usize = 2;

/// What the brief gets after it: the schema, and how to answer.
pub(super) fn instruction(schema: &Value) -> String {
    let schema = serde_json::to_string_pretty(schema).unwrap_or_else(|_| schema.to_string());
    format!(
        "\n\nEnd your turn with your answer as ONE JSON value that matches this JSON Schema, alone in your last message (a ```json fence around it is fine, nothing else):\n\n```json\n{schema}\n```"
    )
}

/// The JSON value `answer` holds, when it matches `schema`; Err says why
/// not. The value is a ```json fence's (the last), else the whole answer,
/// else the first one in it.
pub(super) fn answer_value(answer: &str, schema: &Value) -> Result<Value, String> {
    let value = json_in(answer).ok_or_else(|| "it holds no JSON value".to_string())?;
    fit_value(schema, &value)?;
    Ok(value)
}

/// What a subagent whose answer does not match is told, `left` tries after this.
fn told(why: &str, left: usize) -> String {
    let tries = match left {
        0 => "this is the last try".to_string(),
        1 => "one more try after this".to_string(),
        n => format!("{n} more tries after this"),
    };
    format!(
        "Your answer does not match the JSON Schema you were given: {why}. Answer again with only the JSON value that matches it ({tries})."
    )
}

fn json_in(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Some(v) = last_fence(text).and_then(|block| serde_json::from_str(block).ok()) {
        return Some(v);
    }
    if let Ok(v) = serde_json::from_str(text) {
        return Some(v);
    }
    let start = text.find(['{', '['])?;
    let mut values = serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>();
    values.next()?.ok()
}

/// What the last closed ``` fence of `text` holds, past its language word.
fn last_fence(text: &str) -> Option<&str> {
    let parts: Vec<&str> = text.split("```").collect();
    // Fenced is every odd part that has a closing fence after it.
    let closed = parts.len().checked_sub(2)?;
    let last = if closed % 2 == 1 {
        closed
    } else {
        closed.checked_sub(1)?
    };
    let block = parts[last];
    let body = match block.split_once('\n') {
        Some((word, rest)) if !word.trim().contains(['{', '[']) => rest,
        _ => block,
    };
    Some(body.trim())
}

/// A member's hooks with its answer held to `schema`: the host's (or the
/// conversation's) for everything, and before its turn ends, its answer
/// checked; one that does not match keeps the turn going with why, at most
/// [`SCHEMA_RETRIES`] times.
pub(super) struct SchemaHooks {
    pub hooks: AgentHooksRef,
    pub schema: Value,
    /// Answers told to try again so far.
    pub retried: AtomicUsize,
}

impl SchemaHooks {
    pub(super) fn new(hooks: AgentHooksRef, schema: Value) -> Self {
        Self {
            hooks,
            schema,
            retried: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
#[warn(clippy::missing_trait_methods)]
impl AgentHooks for SchemaHooks {
    fn on_message(&self, msg: &Message) {
        self.hooks.on_message(msg);
    }
    fn on_compaction(&self, result: &CompactionResult) {
        self.hooks.on_compaction(result);
    }
    async fn before_model_call(
        &self,
        agent: &mut Agent,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.hooks.before_model_call(agent, cancel).await
    }
    async fn after_model_call(
        &self,
        agent: &mut Agent,
        answer: &AssistantMessage,
        cancel: &CancellationToken,
    ) -> Result<(), BoxError> {
        self.hooks.after_model_call(agent, answer, cancel).await
    }
    /// The host's check first; then, for a turn that ends with an answer,
    /// whether it matches the schema.
    async fn before_turn_end(
        &self,
        agent: &mut Agent,
        outcome: &TurnOutcome,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        if let Some(go_on) = self.hooks.before_turn_end(agent, outcome, cancel).await? {
            return Ok(Some(go_on));
        }
        if outcome.stop_reason != StopReason::EndTurn || outcome.error.is_some() {
            return Ok(None);
        }
        let Some(Message::Assistant(answer)) = agent.history().last() else {
            return Ok(None);
        };
        let Err(why) = answer_value(&answer.text(), &self.schema) else {
            return Ok(None);
        };
        let retried = self.retried.fetch_add(1, Ordering::SeqCst);
        Ok((retried < SCHEMA_RETRIES).then(|| told(&why, SCHEMA_RETRIES - retried - 1)))
    }
    async fn before_effects(&self) {
        self.hooks.before_effects().await;
    }
    async fn attach_media(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        self.hooks.attach_media(text, cancel).await
    }
    fn on_media_withheld(&self, parts: &[MediaPart], model: &str) {
        self.hooks.on_media_withheld(parts, model);
    }
    fn on_effort_fitted(&self, model: &str, used: Effort) {
        self.hooks.on_effort_fitted(model, used);
    }
    fn on_warning(&self, text: &str) {
        self.hooks.on_warning(text);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema() -> Value {
        json!({"type": "object", "properties": {"n": {"type": "integer"}}, "required": ["n"]})
    }

    #[test]
    fn the_value_is_found_in_a_fence_alone_or_after_words() {
        for answer in [
            "{\"n\": 1}",
            "Here it is:\n```json\n{\"n\": 1}\n```",
            "```\n{\"n\": 1}\n```\n",
            "Done. {\"n\": 1}\n\n[messages that reached it after it finished, unread:]",
        ] {
            assert_eq!(
                answer_value(answer, &schema()),
                Ok(json!({"n": 1})),
                "{answer}"
            );
        }
    }

    #[test]
    fn an_answer_that_does_not_match_says_why() {
        assert_eq!(
            answer_value("no idea", &schema()).unwrap_err(),
            "it holds no JSON value"
        );
        assert_eq!(
            answer_value("{\"n\": \"one\"}", &schema()).unwrap_err(),
            "`n` is \"one\", not integer"
        );
        assert!(told("x", 0).contains("this is the last try"));
    }
}
