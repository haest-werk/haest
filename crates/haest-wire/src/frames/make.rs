//! How a host makes the frames it builds by hand: a terminal's question, a
//! reply.

use serde_json::Value;

use super::{Level, Outbound};

impl Outbound {
    /// A terminal's question `text`, at `level` ([`Level::Warning`] for an
    /// approval), naming no approval ask: [`with_approval`](Self::with_approval)
    /// names the one it is the other side of.
    ///
    /// ```
    /// use haest_wire::{Level, Outbound};
    ///
    /// let pick = Outbound::ask("Which color? 1-3: ", Level::Info);
    /// let line = serde_json::to_string(&pick)?;
    /// assert_eq!(line, r#"{"type":"ask","text":"Which color? 1-3: ","level":"info"}"#);
    ///
    /// // An approval's level is the one a frame without a level reads as.
    /// let allow = Outbound::ask("Allow Bash? ", Level::Warning).with_approval(3);
    /// let line = serde_json::to_string(&allow)?;
    /// assert_eq!(line, r#"{"type":"ask","text":"Allow Bash? ","approval":3}"#);
    /// assert!(matches!(
    ///     serde_json::from_str::<Outbound>(&line)?,
    ///     Outbound::Ask { level: Level::Warning, approval: Some(3), .. }
    /// ));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn ask(text: impl Into<String>, level: Level) -> Self {
        Outbound::Ask {
            text: text.into(),
            approval: None,
            level,
        }
    }

    /// The same question, the terminal's side of approval ask `ask`; any
    /// other frame stays as it is.
    #[must_use]
    pub fn with_approval(mut self, ask: u64) -> Self {
        if let Outbound::Ask { approval, .. } = &mut self {
            *approval = Some(ask);
        }
        self
    }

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
