//! How a host makes the frames that carry more than one fact.

use serde_json::Value;

use super::Outbound;

impl Outbound {
    /// A reply that did it, giving back `result` (if any).
    pub fn done(id: impl Into<String>, result: Option<Value>) -> Self {
        Outbound::Reply {
            id: id.into(),
            ok: true,
            result,
            error: None,
            code: None,
        }
    }

    /// A reply that refuses, saying why.
    pub fn refused(id: impl Into<String>, error: impl std::fmt::Display) -> Self {
        Outbound::Reply {
            id: id.into(),
            ok: false,
            result: None,
            error: Some(error.to_string()),
            code: None,
        }
    }

    /// The same reply, refused with `code` ([`RETRY_LATER`](crate::RETRY_LATER)); a reply that
    /// did it stays as it is.
    #[must_use]
    pub fn with_code(mut self, with: &str) -> Self {
        if let Outbound::Reply {
            ok: false, code, ..
        } = &mut self
        {
            *code = Some(with.to_string());
        }
        self
    }
}
