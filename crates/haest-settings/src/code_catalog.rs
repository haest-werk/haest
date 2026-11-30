//! [`CodeCatalog`]: what the Code tool's description lists of the tools a
//! program may call.

haest_core::word_enum! {
    /// What the Code tool's description lists of the tools a program may
    /// call (the `code_catalog` setting). Either way a program calls every
    /// one of them, finds it in `TOOL_NAMES` and reads it with `describe()`.
    ///
    /// `deferred` and `auto` act on the tools of each configured MCP server
    /// haest starts, while `deferred_tools` defers MCP tools (`proxy` or
    /// `grow`): a server's line stands for all of its tools, the ones the
    /// model has loaded too, so Code's list does not move when the model
    /// loads one. With `deferred_tools` off they list what `all` does.
    ///
    /// ```
    /// use haest_settings::CodeCatalog;
    ///
    /// assert_eq!(CodeCatalog::default(), CodeCatalog::All);
    /// assert_eq!("auto".parse(), Ok(CodeCatalog::Auto));
    /// assert_eq!(CodeCatalog::WORDS, ["all", "deferred", "auto"]);
    /// ```
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    #[non_exhaustive]
    pub enum CodeCatalog ("code catalog") {
        /// Every tool a program may call, a signature line each, cut to
        /// `+N more` past the budget (`code_catalog_tokens`).
        #[default]
        All = "all",
        /// Every server's tools out of the list: one line per server stands
        /// for them, made from its name alone, so the description stays the
        /// same as servers connect; `describe('mcp__<server>__*')` lists
        /// their signatures.
        Deferred = "deferred",
        /// Everything while it fits the budget (the same bytes as `all`);
        /// past it, servers leave the list as `deferred` has them, the one
        /// whose tools take the most of it first, until the rest fits.
        /// Built-in tools never leave: a list that still does not fit with
        /// every server out is cut to `+N more` as `all` cuts it.
        Auto = "auto",
    }
}
