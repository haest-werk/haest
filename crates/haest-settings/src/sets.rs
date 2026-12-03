//! The settings that pick several things by word: which built-in tools, which
//! instruction files, which skill dirs, which ANVIL blocks. Each is a struct of switches, so a host
//! that hardcodes one gets a compile error for a typo; each also answers by
//! word ([`WordSet`](haest_core::words::WordSet)), the spelling a config file
//! and a flag use. The instruction files and skill dirs are haest-core's own
//! ([`ContextSources`](haest_core::context::ContextSources),
//! [`SkillSources`](haest_core::skills::SkillSources)).

haest_core::word_set! {
    /// Which of haest's built-in tools the model gets, one switch per tool.
    ///
    /// Each field is also a word ([`WordSet`](haest_core::words::WordSet)): the
    /// field's name is how a config file, a `HAEST_TOOLS` list and `--tools`
    /// spell it. `NONE` has every switch off, `ALL` every one on. haest-tools
    /// names each switch a `haest_tools::BuiltinTool`, whose `as_str` is the
    /// word, and builds the tools a set turns on:
    /// `builtin_tools_where(|t| tools.has(t.as_str()), opts)`.
    ///
    /// ```
    /// use haest_settings::BuiltinTools;
    ///
    /// let tools = BuiltinTools { read: true, bash: true, ..BuiltinTools::NONE };
    /// assert!(tools.has("bash") && !tools.has("write"));
    /// assert_eq!(BuiltinTools::ALL.words(), BuiltinTools::WORDS);
    /// ```
    pub BuiltinTools ("tool") {
        /// Read: a file's contents.
        read,
        /// Write: create or replace a file.
        write,
        /// Edit: replace a string in a file.
        edit,
        /// Bash, and BashOutput / KillShell where background jobs run.
        bash,
        /// Grep: search file contents (ripgrep).
        grep,
        /// Glob: find files by name pattern.
        glob,
        /// WebFetch: one public web page into the context, as markdown.
        web_fetch,
        /// TaskCreate, TaskUpdate, TaskList and TaskGet: the conversation's task board.
        tasks,
        /// Skill: load one skill's full `SKILL.md`, by name.
        skill,
    }
}

haest_core::word_set! {
    /// The ANVIL blocks a host can answer, one switch per kind: the `anvil`
    /// setting. ANVIL is an open spec for fenced blocks a model writes in
    /// its reply; a host draws each as a control, and the human's answer
    /// comes back as a `<stamp>` tag in the next user turn.
    ///
    /// haest-mods' `AnvilMod` teaches the model the kinds that are on, and
    /// no other. Empty ([`NONE`](Self::NONE), the bare value) is off: the
    /// mod is not loaded. Each field is also a word
    /// ([`WordSet`](haest_core::words::WordSet)), as a config file, a
    /// `HAEST_ANVIL` list and `--anvil` spell it.
    ///
    /// A kind joins the set when haest learns to teach it, in a minor
    /// release: build one from words, or from [`NONE`](Self::NONE) with the
    /// fields you set, never as a struct literal.
    ///
    /// [`ALL`](Self::ALL) grows with it. A host that hands `ALL` to its
    /// model commits to drawing and answering every kind a later haest
    /// adds, with no change on its side: the model is taught a new kind the
    /// day the host upgrades, and asks with it. A host that draws a fixed
    /// set names those kinds instead, so an upgrade never teaches the model
    /// a block nobody can answer.
    ///
    /// ```
    /// use haest_settings::AnvilKinds;
    ///
    /// # fn main() -> Result<(), haest_core::words::UnknownWord> {
    /// let kinds = AnvilKinds::from_words(["input", "choice"])?;
    /// assert_eq!(kinds.words(), ["choice", "input"]);
    ///
    /// let mut scale = AnvilKinds::NONE;
    /// scale.scale = true;
    /// assert_eq!(scale.words(), ["scale"]);
    /// assert!(AnvilKinds::default().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    #[non_exhaustive]
    pub AnvilKinds ("anvil kind") {
        /// `@choice`: one row of a few, or several (`select=many`).
        choice,
        /// `@gallery`: the same rows drawn as cards (images, swatches,
        /// typefaces).
        gallery,
        /// `@input`: a handful of typed fields.
        input,
        /// `@scale`: one or more dials between two named poles.
        scale,
    }
}
