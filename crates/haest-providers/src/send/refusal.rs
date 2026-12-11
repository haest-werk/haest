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
    /// OpenRouter's own name for the failure, `error.metadata.error_type`.
    error_type: Option<String>,
    /// `error.type`: OpenAI's and Anthropic's name, often a generic one
    /// (`invalid_request_error`) beside a specific `code`.
    kind_word: Option<String>,
    /// What haest adds after the API's words: why it did not get past it.
    note: Option<String>,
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
            error_type: field("/error/metadata/error_type"),
            kind_word: field("/error/type"),
            note: None,
        }
    }

    /// The same refusal, with `note` said after the API's words.
    pub(crate) fn with_note(mut self, note: String) -> Self {
        self.note = Some(note);
        self
    }

    /// What sort of failure it was ([`classify`]).
    pub(crate) fn kind(&self) -> Option<ErrorKind> {
        classify(
            [
                self.error_type.as_deref(),
                self.code.as_deref(),
                self.kind_word.as_deref(),
            ],
            Some(self.status),
            self.detail.as_deref().unwrap_or_default(),
        )
    }

    /// The output tokens a 402 says the key can only afford
    /// ([`affordable`](super::clamp::affordable)); None for any other refusal.
    pub(crate) fn affordable(&self) -> Option<u32> {
        if self.status != 402 {
            return None;
        }
        super::clamp::affordable(self.detail.as_deref()?)
    }

    /// Whether it is a `status` refusing the field `param` for `code`.
    pub(crate) fn is(&self, status: u16, param: &str, code: &str) -> bool {
        self.status == status
            && self.param.as_deref() == Some(param)
            && self.code.as_deref() == Some(code)
    }
}

/// What sort of failure an API reported: by its own words, most specific
/// first (OpenRouter's `error_type`, a `code`, then the generic `type` OpenAI
/// and Anthropic send), else by the phrase Anthropic gives a context overflow
/// (a 400 `invalid_request_error`), else by the status.
pub(crate) fn classify(
    words: [Option<&str>; 3],
    status: Option<u16>,
    message: &str,
) -> Option<ErrorKind> {
    let by_word = words.into_iter().flatten().find_map(kind_of_word);
    let kind = by_word.or_else(|| status.and_then(kind_of_status));
    match kind {
        Some(ErrorKind::InvalidRequest) if message.contains("prompt is too long") => {
            Some(ErrorKind::ContextLength)
        }
        kind => kind,
    }
}

/// What sort of failure an error event in a stream reported (`data`, the
/// event's JSON): the `error` object it carries, or the event itself, whose
/// numeric `code` is the HTTP status OpenRouter reports mid-stream.
pub(crate) fn kind_of_event(data: &str) -> Option<ErrorKind> {
    let event: Value = serde_json::from_str(data).ok()?;
    let error = event
        .get("error")
        .filter(|e| e.is_object())
        .unwrap_or(&event);
    let word = |path: &str| error.pointer(path).and_then(Value::as_str);
    let status = error
        .get("code")
        .and_then(Value::as_u64)
        .and_then(|c| u16::try_from(c).ok());
    classify(
        [word("/metadata/error_type"), word("/code"), word("/type")],
        status,
        word("/message").unwrap_or_default(),
    )
}

fn kind_of_status(status: u16) -> Option<ErrorKind> {
    match status {
        400 | 422 => Some(ErrorKind::InvalidRequest),
        401 => Some(ErrorKind::Unauthorized),
        402 => Some(ErrorKind::PaymentRequired),
        403 => Some(ErrorKind::Forbidden),
        408 | 504 => Some(ErrorKind::Timeout),
        429 => Some(ErrorKind::RateLimited),
        502 | 503 | 529 => Some(ErrorKind::Overloaded),
        _ => None,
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
            Some(detail) => write!(f, "{} {detail}", self.status)?,
            None => write!(f, "{} status code (no body)", self.status)?,
        }
        match &self.note {
            Some(note) => write!(f, " ({note})"),
            None => Ok(()),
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
