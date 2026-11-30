//! [`CodeCatalog`]: what the Code tool's description lists of the tools a
//! program may call.

haest_core::word_enum! {
    /// What the Code tool's description lists of the tools a program may
    /// call (the `code_catalog` setting). Either way a program calls every
    /// one of them, finds it in `TOOL_NAMES` and reads it with `describe()`.
    ///
    /// ```
    /// use haest_settings::CodeCatalog;
    ///
    /// assert_eq!(CodeCatalog::default(), CodeCatalog::All);
    /// assert_eq!("deferred".parse(), Ok(CodeCatalog::Deferred));
    /// assert_eq!(CodeCatalog::WORDS, ["all", "deferred"]);
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[non_exhaustive]
    pub enum CodeCatalog ("code catalog") {
        /// Every tool a program may call, a signature line each.
        #[default]
        All = "all",
        /// The MCP tools `deferred_tools` holds back from the model are left
        /// out too: one line per configured MCP server stands for its tools,
        /// made from its name alone, so the description stays the same as
        /// servers connect; `describe('mcp__<server>__*')` lists their
        /// signatures. With `deferred_tools` off, the same as `all`.
        Deferred = "deferred",
    }
}
