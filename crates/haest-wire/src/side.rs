//! A side question's thread and answer, as the `side_question` request and
//! its reply carry them.

use serde::{Deserialize, Serialize};

/// One earlier question of a side thread and its answer: a
/// [`side_question`](crate::Request::SideQuestion)'s `history`, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SideExchange {
    /// What was asked.
    pub question: String,
    /// What the model answered.
    pub response: String,
}

impl SideExchange {
    /// `question`, answered with `response`.
    pub fn new(question: impl Into<String>, response: impl Into<String>) -> Self {
        Self {
            question: question.into(),
            response: response.into(),
        }
    }
}

/// The reply's result to a [`side_question`](crate::Request::SideQuestion):
/// `{"response": ..., "modelSpec": ..., "usage": ...}`.
///
/// `usage` is what the call cost, in the shape a `turn_end` frame's `usage`
/// has (haest-core's `Usage`: `input`, `output`, `cacheRead`, `cacheWrite`,
/// `reasoning`, `costUsd` when the model is priced, and `estimated: true`
/// when some of it is haest's estimate, the call cut before its provider
/// counted it). It is already in
/// the conversation's spend, the `usd` of its status: a host logs it per
/// request from here and never adds it to that `usd` again. This crate does
/// not depend on haest-core, so the type is the caller's: a Rust host reads
/// `SideAnswer<haest_core::Usage>`, and any other reader the JSON as it is
/// (the default, a [`serde_json::Value`]).
///
/// ```
/// use haest_wire::SideAnswer;
/// use serde_json::json;
///
/// let usage = json!({"input": 1200, "output": 30, "cacheRead": 0, "cacheWrite": 0, "reasoning": 0, "costUsd": 0.004});
/// let answer = SideAnswer::new("It waits on the tests.", "anthropic:claude-opus-5-5", usage);
/// let json = serde_json::to_value(&answer)?;
/// assert_eq!(json["response"], "It waits on the tests.");
/// assert_eq!(json["modelSpec"], "anthropic:claude-opus-5-5");
/// assert_eq!(json["usage"]["costUsd"], 0.004);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SideAnswer<U = serde_json::Value> {
    /// The model's answer.
    pub response: String,
    /// The model it asked, `provider:model`.
    pub model_spec: String,
    /// What the call cost, as a turn's usage says it.
    pub usage: U,
}

impl<U> SideAnswer<U> {
    /// `response`, from the model `model_spec`, at the cost `usage`.
    pub fn new(response: impl Into<String>, model_spec: impl Into<String>, usage: U) -> Self {
        Self {
            response: response.into(),
            model_spec: model_spec.into(),
            usage,
        }
    }
}
