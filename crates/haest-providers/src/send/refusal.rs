//! A request that got no answer to read ([`SendError`]), and a refused one
//! as the human reads it ([`Refusal`]): the status and the API's own
//! message, like the SDKs say it, plus what its error body names (`param`,
//! `code`), so a dialect tells one refusal from another without reading
//! its words.

use std::fmt;

use haest_core::messages::ErrorKind;
use serde_json::Value;

/// Why [`Sender::send`](super::Sender::send) has no answer: the server
/// refused the request, or it never answered (cancelled, a network error,
/// a URL never sent to).
#[derive(Debug)]
pub(crate) enum SendError {
    Refused(Refusal),
    Failed(String),
}

impl From<String> for SendError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// A refused request: `"<status> <the API's own message>"`.
#[derive(Debug)]
pub(crate) struct Refusal {
    status: u16,
    /// `error.message`, else a top-level `message`, else the body as sent
    /// (its first 2000 characters); None for an empty body.
    detail: Option<String>,
    /// `error.param`: the request field it refused.
    param: Option<String>,
    /// `error.code`: why.
    code: Option<String>,
    /// The API's own name for the failure: OpenRouter's
    /// `error.metadata.error_type`, else the `error.type` OpenAI and
    /// Anthropic send.
    error_type: Option<String>,
}

impl Refusal {
    /// The refusal `body` (read so far) says, with `status`.
    pub(crate) fn new(status: u16, body: &str) -> Self {
        let body = body.trim();
        let json: Option<Value> = serde_json::from_str(body).ok();
        let field = |path: &str| {
            let v = json.as_ref()?.pointer(path)?;
            v.as_str().map(str::to_string)
        };
        let message = field("/error/message").or_else(|| field("/message"));
        let detail = (!body.is_empty())
            .then(|| message.unwrap_or_else(|| body.chars().take(2000).collect()));
        Self {
            status,
            detail,
            param: field("/error/param"),
            code: field("/error/code"),
            error_type: field("/error/metadata/error_type").or_else(|| field("/error/type")),
        }
    }

    /// What sort of failure it was: by the API's own words (`error_type`,
    /// then `code`), else by the status; None when neither says.
    pub(crate) fn kind(&self) -> Option<ErrorKind> {
        let by_word = [self.error_type.as_deref(), self.code.as_deref()]
            .into_iter()
            .flatten()
            .find_map(kind_of_word);
        by_word.or(match self.status {
            400 | 422 => Some(ErrorKind::InvalidRequest),
            401 => Some(ErrorKind::Unauthorized),
            402 => Some(ErrorKind::PaymentRequired),
            403 => Some(ErrorKind::Forbidden),
            408 | 504 => Some(ErrorKind::Timeout),
            429 => Some(ErrorKind::RateLimited),
            503 | 529 => Some(ErrorKind::Overloaded),
            _ => None,
        })
    }

    /// Whether it is a `status` refusing the field `param` for `code`.
    pub(crate) fn is(&self, status: u16, param: &str, code: &str) -> bool {
        self.status == status
            && self.param.as_deref() == Some(param)
            && self.code.as_deref() == Some(code)
    }
}

/// The kind an API's own word names: OpenRouter's `error_type` vocabulary,
/// OpenAI's `code`s and Anthropic's `error.type`s.
fn kind_of_word(word: &str) -> Option<ErrorKind> {
    Some(match word {
        "payment_required" | "insufficient_quota" | "billing_error" => ErrorKind::PaymentRequired,
        "rate_limit_exceeded" | "rate_limit_error" => ErrorKind::RateLimited,
        "provider_overloaded" | "provider_unavailable" | "overloaded_error" => {
            ErrorKind::Overloaded
        }
        "context_length_exceeded" | "token_limit_exceeded" => ErrorKind::ContextLength,
        "authentication" | "authentication_error" | "invalid_api_key" => ErrorKind::Unauthorized,
        "permission_denied" | "permission_error" => ErrorKind::Forbidden,
        "content_policy_violation" | "refusal" => ErrorKind::ContentPolicy,
        "timeout" => ErrorKind::Timeout,
        "invalid_request" | "invalid_prompt" | "invalid_request_error" => ErrorKind::InvalidRequest,
        _ => return None,
    })
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            Some(detail) => write!(f, "{} {detail}", self.status),
            None => write!(f, "{} status code (no body)", self.status),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_message_is_preferred_over_the_raw_body() {
        let detail = |body| Refusal::new(400, body).detail;
        let openai = r#"{"error":{"message":"bad model","type":"invalid_request_error"}}"#;
        assert_eq!(detail(openai).as_deref(), Some("bad model"));
        assert_eq!(detail(r#"{"message":"top"}"#).as_deref(), Some("top"));
        assert_eq!(detail("plain").as_deref(), Some("plain"));
        assert_eq!(detail(" "), None);
    }

    #[test]
    fn a_refusal_is_told_by_its_status_field_and_code() {
        let body =
            r#"{"error":{"message":"m","param":"reasoning.summary","code":"unsupported_value"}}"#;
        let refusal = Refusal::new(400, body);
        assert!(refusal.is(400, "reasoning.summary", "unsupported_value"));
        assert!(!refusal.is(400, "reasoning.summary", "invalid_value"));
        assert!(!refusal.is(400, "reasoning.effort", "unsupported_value"));
        assert!(!Refusal::new(422, body).is(400, "reasoning.summary", "unsupported_value"));
        assert!(!Refusal::new(400, "plain").is(400, "reasoning.summary", "unsupported_value"));
    }
}
