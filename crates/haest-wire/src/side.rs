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
/// `{"response": ..., "modelSpec": ...}`.
///
/// ```
/// use haest_wire::SideAnswer;
///
/// let answer = SideAnswer::new("It waits on the tests.", "anthropic:claude-opus-5-5");
/// let json = serde_json::to_value(&answer)?;
/// assert_eq!(json["response"], "It waits on the tests.");
/// assert_eq!(json["modelSpec"], "anthropic:claude-opus-5-5");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SideAnswer {
    /// The model's answer.
    pub response: String,
    /// The model it asked, `provider:model`.
    pub model_spec: String,
}

impl SideAnswer {
    /// `response`, from the model `model_spec`.
    pub fn new(response: impl Into<String>, model_spec: impl Into<String>) -> Self {
        Self {
            response: response.into(),
            model_spec: model_spec.into(),
        }
    }
}
