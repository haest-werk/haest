//! How hard a request asks the model to reason ([`Effort`]), and what of
//! that reasoning comes back ([`ThinkingDisplay`]).

crate::word_enum! {
    /// haest's reasoning levels, cheapest first. `Off` turns reasoning off
    /// where the model allows it.
    ///
    /// A request carries one as asked; the loop fits it to what the model
    /// accepts, per request. Written as its word (`"high"`) everywhere.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    #[non_exhaustive]
    pub enum Effort ("effort") {
        /// No reasoning, where the model can stop.
        Off = "off",
        /// The least reasoning.
        Low = "low",
        /// More than `low`.
        Medium = "medium",
        /// More than `medium`.
        High = "high",
        /// More than `high`.
        Xhigh = "xhigh",
        /// The most the model does.
        Max = "max",
    }
}

crate::word_enum! {
    /// Whether a request asks the provider for the model's thinking text: the
    /// `thinking_display` setting. The model thinks the same either way; only
    /// what comes back differs. [`Effort::Off`] asks for no thinking and so
    /// for no text. With no [`effort`](crate::ProviderRequest::effort), only a
    /// model that thinks unasked shows any
    /// ([`Provider::summary_needs_effort`](crate::Provider::summary_needs_effort)).
    ///
    /// Written as its word (`"summarized"`) everywhere. More values may come
    /// in a minor release.
    ///
    /// ```
    /// use haest_core::{ProviderRequest, ThinkingDisplay, provider::Effort};
    ///
    /// let req = ProviderRequest::new("claude-opus-5-5", vec![])
    ///     .with_effort(Effort::High)
    ///     .with_thinking_display(ThinkingDisplay::Summarized);
    /// assert_eq!(req.thinking_display, ThinkingDisplay::Summarized);
    /// assert_eq!(ThinkingDisplay::default(), ThinkingDisplay::Omitted);
    /// assert_eq!("summarized".parse(), Ok(ThinkingDisplay::Summarized));
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    #[non_exhaustive]
    pub enum ThinkingDisplay ("thinking display") {
        /// Ask for nothing, the default: no Anthropic `display` and no
        /// OpenAI `reasoning.summary`, the request haest sent before the
        /// setting. A model shows what its own default shows (Claude 4.6 and
        /// older a summary, Claude 5 and later nothing), and a provider that
        /// sends the text unasked (OpenRouter) still sends it.
        #[default]
        Omitted = "omitted",
        /// Ask for a summary of the model's thinking: Anthropic's
        /// `display: "summarized"`, which costs no extra tokens (the thinking
        /// is billed either way), and OpenAI's `reasoning.summary: "auto"`,
        /// which OpenAI gives only to an organization it has verified.
        Summarized = "summarized",
    }
}
