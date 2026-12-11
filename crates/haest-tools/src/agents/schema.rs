//! A typed answer ([`SpawnInput::schema`](super::SpawnInput::schema), the
//! Agent tool's `schema` from a program): the subagent's brief asks it to
//! end with one JSON value that matches the schema; when its answer does
//! not, it is told what is wrong and answers again, at most
//! [`SCHEMA_RETRIES`] times unless the host says otherwise
//! ([`AgentToolOptions::with_schema_retries`](super::AgentToolOptions::with_schema_retries)),
//! in the same turn; the value its last answer holds is the call's result,
//! or the call fails with why it is not.
//!
//! The answer is held to haest-core's one schema check, read strictly
//! (`fit_value`).

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use haest_core::{
    __private::{TYPE_NAMES, fit_value, unknown_type},
    Agent, AgentHooks, AgentHooksRef, AssistantMessage, BoxError, StopReason, TurnOutcome,
    compaction::CompactionResult,
    messages::{MediaPart, Message, last_answer},
    provider::Effort,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

/// How many times a subagent whose answer does not match its schema is
/// told why and asked again, in its turn, by default
/// ([`AgentToolOptions::with_schema_retries`](super::AgentToolOptions::with_schema_retries)).
pub const SCHEMA_RETRIES: usize = 2;

/// Why a typed answer cannot be in the background, for the Agent tool and
/// the hub alike.
pub(super) const NOT_IN_BACKGROUND: &str =
    "schema needs the answer as the call's result: drop run_in_background";

/// Why the hub refuses `schema` before the spawn: a `type` JSON Schema
/// does not have, at any depth, would fail every answer after the whole
/// task. None for a schema it takes.
pub(super) fn unknown_type_in(schema: &Value) -> Option<String> {
    let bad = unknown_type(schema)?;
    let at = match bad.at.as_str() {
        "" => "at its top".to_string(),
        at => format!("at {at}"),
    };
    Some(format!(
        "schema: `type` {} {at} is not a JSON Schema type; the types are {}",
        bad.name,
        TYPE_NAMES.join(", ")
    ))
}

/// What the brief gets after it: the schema, and how to answer.
pub(super) fn instruction(schema: &Value) -> String {
    let schema = serde_json::to_string_pretty(schema).unwrap_or_else(|_| schema.to_string());
    format!(
        "\n\nEnd your turn with your answer as ONE JSON value that matches this JSON Schema, alone in your last message (a ```json fence around it is fine, nothing else):\n\n```json\n{schema}\n```"
    )
}

/// The JSON value `answer` holds, when it matches `schema`; Err says why
/// not. The value is the whole answer, else its last fence's, else the
/// one the fence or the answer starts with, else the first one in its
/// prose ([`json_in`]).
pub(super) fn answer_value(answer: &str, schema: &Value) -> Result<Value, String> {
    let value = json_in(answer)?;
    fit_value(schema, &value)?;
    Ok(value)
}

/// How many places that start with `{` or `[` [`json_in`] tries, so an
/// answer full of braces that are no JSON (code) stays cheap.
const STARTS_TRIED: usize = 64;

/// The JSON value `text` holds: the whole of it, else what its last fence
/// holds, else the value the fence or the answer starts with (text may
/// follow it). An answer that is prose around a value: the first value
/// from a `{` or `[` on (one that starts no JSON, a placeholder in the
/// prose, is passed over). Err says why there is none: a fence or an
/// answer that starts as JSON and breaks gets the parser's own words, and
/// is never searched for a value inside it.
fn json_in(text: &str) -> Result<Value, String> {
    let text = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return Ok(v);
    }
    let fence = last_fence(text);
    let fenced = fence.map(serde_json::from_str::<Value>);
    if let Some(Ok(v)) = fenced {
        return Ok(v);
    }
    match (fence.and_then(leading), leading(text)) {
        (Some(Ok(v)), _) | (_, Some(Ok(v))) => return Ok(v),
        (Some(Err(e)), _) => return Err(format!("its last fence holds no JSON value ({e})")),
        (None, Some(Err(e))) => return Err(format!("it is not JSON ({e})")),
        (None, None) => {}
    }
    let starts = text.match_indices(['{', '[']).take(STARTS_TRIED);
    for (at, _) in starts {
        if let Some(Ok(v)) = leading(&text[at..]) {
            return Ok(v);
        }
    }
    Err(match fenced {
        Some(Err(e)) => format!("its last fence holds no JSON value ({e})"),
        _ => "it holds no JSON value".into(),
    })
}

/// The value `text` starts with, when it starts as one (`{` or `[`), read
/// up to its end; None when it does not start so.
fn leading(text: &str) -> Option<Result<Value, serde_json::Error>> {
    if !text.starts_with(['{', '[']) {
        return None;
    }
    serde_json::Deserializer::from_str(text)
        .into_iter::<Value>()
        .next()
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
/// `retries` times.
pub(super) struct SchemaHooks {
    pub hooks: AgentHooksRef,
    pub schema: Value,
    /// How many times an answer that does not match is asked again.
    pub retries: usize,
    /// Answers told to try again so far.
    pub retried: AtomicUsize,
}

impl SchemaHooks {
    pub(super) fn new(hooks: AgentHooksRef, schema: Value, retries: usize) -> Self {
        Self {
            hooks,
            schema,
            retries,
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
    /// whether it matches the schema. A turn that wound down is not asked
    /// again: its answer comes back to the parent as stopped early whatever
    /// it holds, so a try-again call would be paid for nothing.
    async fn before_turn_end(
        &self,
        agent: &mut Agent,
        outcome: &TurnOutcome,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, BoxError> {
        if let Some(go_on) = self.hooks.before_turn_end(agent, outcome, cancel).await? {
            return Ok(Some(go_on));
        }
        if outcome.stop_reason != StopReason::EndTurn
            || outcome.error.is_some()
            || outcome.wound_down.is_some()
        {
            return Ok(None);
        }
        let Some(answer) = last_answer(agent.history()) else {
            return Ok(None);
        };
        let Err(why) = answer_value(&answer.text(), &self.schema) else {
            return Ok(None);
        };
        let retried = self.retried.fetch_add(1, Ordering::SeqCst);
        Ok((retried < self.retries).then(|| told(&why, self.retries - retried - 1)))
    }
    fn can_wake(&self, turn_started: std::time::Instant) -> bool {
        self.hooks.can_wake(turn_started)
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

    /// An answer that is JSON as a whole is that value, whatever fence one
    /// of its strings holds.
    #[test]
    fn the_whole_answer_is_read_before_a_fence_inside_it() {
        let answer = "{\"n\": 1, \"note\": \"```[1,2]```\"}";
        assert_eq!(
            answer_value(answer, &json!({"type": "object"})),
            Ok(json!({"n": 1, "note": "```[1,2]```"}))
        );
    }

    /// A brace that starts no JSON (a placeholder in the prose) is passed
    /// over for the next one.
    #[test]
    fn a_brace_that_starts_no_json_is_passed_over() {
        assert_eq!(
            answer_value("Use {x} as the placeholder. {\"n\": 1}", &schema()),
            Ok(json!({"n": 1}))
        );
    }

    /// A fence that is not JSON says where it breaks, for the retry to fix.
    #[test]
    fn a_fence_that_is_not_json_says_where_it_breaks() {
        let why = answer_value("```json\n{\"n\": 1,}\n```", &schema()).unwrap_err();
        assert!(why.contains("column"), "{why}");
    }

    /// An answer, or its last fence, that starts as a JSON value and breaks
    /// gets the parser's words: it is never searched for a value inside it,
    /// which would be the wrong value, or a wrong reason to try again.
    #[test]
    fn a_broken_value_is_not_searched_for_one_inside_it() {
        let loose = json!({"type": "object"});
        for answer in [
            "{\"meta\": {\"draft\": true}, \"n\": 2,}",
            "{\"files\": [\"a.rs\"], \"n\": 1,}",
            "Here:\n```json\n{\"files\": [\"a.rs\"], \"n\": 1,}\n```",
        ] {
            let why = answer_value(answer, &loose).unwrap_err();
            assert!(why.contains("trailing comma"), "{answer}: {why}");
        }
        // A value that starts the answer is read up to its end.
        assert_eq!(
            answer_value("{\"n\": 1}\n\nThat is the count.", &schema()),
            Ok(json!({"n": 1}))
        );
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
