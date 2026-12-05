//! [`Token`]: a credential a frame carries, kept out of `Debug` output.

use serde::{Deserialize, Serialize};

/// A credential a frame carries (a broker's token, in `hello`). On the wire
/// it is the plain string; `Debug` never shows it.
///
/// ```
/// use haest_wire::Token;
///
/// let token = Token::new("sekrit");
/// assert_eq!(format!("{token:?}"), "Token(<redacted>)");
/// assert_eq!(serde_json::to_string(&token)?, r#""sekrit""#);
/// assert_eq!(token.expose(), "sekrit");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Token(String);

impl Token {
    /// `token`, kept out of `Debug` output.
    pub fn new(token: impl Into<String>) -> Self {
        Self(token.into())
    }

    /// The token itself: to check it, or send it on.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for Token {
    fn from(token: String) -> Self {
        Self(token)
    }
}

impl From<&str> for Token {
    fn from(token: &str) -> Self {
        Self(token.into())
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use crate::{Access, Outbound};

    /// A hello's token is a credential: Debug output never shows it, the
    /// line still carries it.
    #[test]
    fn a_hello_never_prints_its_token() {
        let hello = Outbound::Hello {
            session: "x".into(),
            model_spec: "m".into(),
            pid: 1,
            access: Access::Watch,
            token: Some("sekrit-token".into()),
        };
        let shown = format!("{hello:?}");
        assert!(!shown.contains("sekrit-token"), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
        let line = serde_json::to_string(&hello).unwrap();
        assert!(line.contains(r#""token":"sekrit-token""#), "{line}");
    }
}
