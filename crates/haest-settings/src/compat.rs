//! [`CompatMode`]: which request shape a conversation presents to its model.

haest_core::word_enum! {
    /// A model-facing compatibility surface (the `compat` setting).
    ///
    /// `off` is haest's own. `claude-code` presents the interactive Claude
    /// Code request shape haest has a snapshot for: identity, prompt and the
    /// tool surface, filtered to what haest actually implements and has
    /// enabled. It never copies Claude Code's telemetry or per-install
    /// identity. The shape is chosen from the conversation's starting model
    /// and kept for its life; a new model's snapshot is a new conversation.
    ///
    /// ```
    /// use haest_settings::CompatMode;
    ///
    /// assert_eq!(CompatMode::default(), CompatMode::Off);
    /// assert_eq!("claude-code".parse(), Ok(CompatMode::ClaudeCode));
    /// assert_eq!(CompatMode::WORDS, ["off", "claude-code"]);
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[non_exhaustive]
    pub enum CompatMode ("compat mode") {
        /// haest's own prompt and tools.
        #[default]
        Off = "off",
        /// Interactive Claude Code's prompt and tool shape, from haest's
        /// bundled snapshot.
        ClaudeCode = "claude-code",
    }
}
