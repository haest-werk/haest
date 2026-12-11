//! [`QueuedInput`]: what becomes of input sent while a turn runs.

haest_core::word_enum! {
    /// What becomes of input sent to a conversation while one of its turns
    /// runs (the `queued_input` setting): a line typed at its terminal, one
    /// `haest attach` or `haest ctl send` sends, a peer's message. A slash
    /// command is never such input: it runs as a command once the turn
    /// ends. What a background job or subagent sends is not changed either.
    ///
    /// ```
    /// use haest_settings::QueuedInput;
    ///
    /// assert_eq!(QueuedInput::default(), QueuedInput::Steer);
    /// assert_eq!("after_turn".parse(), Ok(QueuedInput::AfterTurn));
    /// assert_eq!(QueuedInput::WORDS, ["steer", "after_turn"]);
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[non_exhaustive]
    pub enum QueuedInput ("queued input") {
        /// It joins the running turn at its next step: after the tool
        /// calls that run, or after an answer that would end the turn,
        /// which then goes on. A tool call that runs (a long command) is
        /// not cut short for it.
        #[default]
        Steer = "steer",
        /// It waits for the running turn to end, and runs as a turn of
        /// its own after it, in the order sent.
        AfterTurn = "after_turn",
    }
}
