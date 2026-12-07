//! What the connection frames that may grow carry: [`Hello`] and [`Reply`]
//! (a refused one made as a [`Refusal`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Access;
use crate::{Token, words::lenient};

/// A connection's first frame: who this is, and what the peer may do. What
/// an [`Outbound::Hello`](crate::Outbound::Hello) frame carries. Made with
/// [`Hello::new`]; it may gain fields, so a pattern ends in `..`.
///
/// ```
/// use haest_wire::{Access, Hello, Outbound};
///
/// let hello = Hello::new("sess-1", "anthropic:claude-x", 42, Access::Watch);
/// let line = serde_json::to_string(&Outbound::Hello(hello))?;
/// assert_eq!(
///     line,
///     r#"{"type":"hello","session":"sess-1","model":"anthropic:claude-x","pid":42,"access":"watch"}"#
/// );
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Hello {
    /// The session file's id.
    pub session: String,
    /// The model, `provider:model` (the key `model`).
    #[serde(rename = "model")]
    pub model_spec: String,
    /// The process id of the conversation.
    pub pid: u32,
    /// What this connection may do.
    #[serde(deserialize_with = "lenient")]
    pub access: Access,
    /// A credential the other end checks (a broker); None elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<Token>,
}

impl Hello {
    /// Conversation `pid`, in `session` on `model_spec` (`provider:model`),
    /// lets this peer do what `access` says. It carries no credential until
    /// [`with_token`](Self::with_token) gives it one.
    pub fn new(
        session: impl Into<String>,
        model_spec: impl Into<String>,
        pid: u32,
        access: Access,
    ) -> Self {
        Self {
            session: session.into(),
            model_spec: model_spec.into(),
            pid,
            access,
            token: None,
        }
    }

    /// The same, carrying `token`, the credential a broker checks.
    #[must_use]
    pub fn with_token(mut self, token: impl Into<Token>) -> Self {
        self.token = Some(token.into());
        self
    }
}

/// The answer to a request, with its `id`: what an
/// [`Outbound::Reply`](crate::Outbound::Reply) frame carries. Made with
/// [`Reply::done`] or [`Reply::refused`]; it may gain fields, so a pattern
/// ends in `..`.
///
/// ```
/// use haest_wire::{Outbound, RETRY_LATER, Reply};
///
/// let busy = Reply::refused("r1", "a turn is running").with_code(RETRY_LATER);
/// let line = serde_json::to_string(&Outbound::Reply(busy.into()))?;
/// assert_eq!(
///     line,
///     r#"{"type":"reply","id":"r1","ok":false,"error":"a turn is running","code":"retry_later"}"#
/// );
/// let done = Reply::done("r2").with_result(serde_json::json!({"n": 1}));
/// let line = serde_json::to_string(&Outbound::Reply(done))?;
/// assert_eq!(line, r#"{"type":"reply","id":"r2","ok":true,"result":{"n":1}}"#);
/// # Ok::<(), serde_json::Error>(())
/// ```
///
/// Only a refusal takes a code: a reply that did it has no kind of refusal.
///
/// ```compile_fail
/// let done = haest_wire::Reply::done("r2").with_code(haest_wire::RETRY_LATER);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Reply {
    /// The request's id.
    pub id: String,
    /// Whether it was done.
    pub ok: bool,
    /// What it gave back, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Why it was refused or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What kind of refusal, for a program: [`RETRY_LATER`](crate::RETRY_LATER)
    /// (the same request may be taken later),
    /// [`INVALID_REQUEST`](crate::INVALID_REQUEST), [`CLOSED`](crate::CLOSED),
    /// a side question's [`MODEL_ERROR`](crate::MODEL_ERROR),
    /// [`NO_ANSWER`](crate::NO_ANSWER), [`NO_MODEL`](crate::NO_MODEL) or
    /// [`OVER_BUDGET`](crate::OVER_BUDGET), or a rewind's
    /// [`UNKNOWN_MESSAGE`](crate::UNKNOWN_MESSAGE),
    /// [`OTHER_SESSION`](crate::OTHER_SESSION) or
    /// [`TURN_OPEN`](crate::TURN_OPEN), or a turn's
    /// [`UNREAD`](crate::UNREAD). None for any other refusal, and for a
    /// reply that did it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl Reply {
    /// Request `id` was done, giving back nothing until
    /// [`with_result`](Self::with_result) gives it something.
    pub fn done(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: true,
            result: None,
            error: None,
            code: None,
        }
    }

    /// Request `id` is refused, saying why: a [`Refusal`], with no code until
    /// [`Refusal::with_code`] gives it one, and the reply through `From`.
    pub fn refused(id: impl Into<String>, error: impl std::fmt::Display) -> Refusal {
        Refusal(Self {
            id: id.into(),
            ok: false,
            result: None,
            error: Some(error.to_string()),
            code: None,
        })
    }

    /// The same reply, giving back `result`. Readers take a result only from
    /// a reply that did it: a refused reply's is ignored.
    #[must_use]
    pub fn with_result(mut self, result: Value) -> Self {
        self.result = Some(result);
        self
    }
}

/// A refused request's [`Reply`], made with [`Reply::refused`]: only a
/// refusal has a kind of refusal, so only this takes a
/// [`code`](Reply::code). It is the reply through `From` (`.into()`).
///
/// ```
/// use haest_wire::{INVALID_REQUEST, Reply};
///
/// let reply: Reply = Reply::refused("r1", "no such job").with_code(INVALID_REQUEST).into();
/// assert_eq!((reply.ok, reply.code.as_deref()), (false, Some(INVALID_REQUEST)));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Refusal(Reply);

impl Refusal {
    /// The same refusal, with `code` ([`RETRY_LATER`](crate::RETRY_LATER)).
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.0.code = Some(code.into());
        self
    }
}

impl From<Refusal> for Reply {
    fn from(refusal: Refusal) -> Self {
        refusal.0
    }
}
