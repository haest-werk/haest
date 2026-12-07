//! The settings that take one word of a fixed set, each a word enum of its
//! own: what [`Config`](crate::Config)'s fields of those settings hold.

haest_core::word_enum! {
    /// What a process haest starts (bash, a background job, an MCP server) gets of
    /// haest's own environment: the `env_passthrough` setting. Codex's
    /// `shell_environment_policy.inherit`. What the `env` setting passes on
    /// purpose comes on top, whichever it is. haest may add a policy in a
    /// minor release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum EnvPassthrough ("env_passthrough") {
        /// Nothing: a process gets only what `env` passes, and an MCP server
        /// its own `env` too.
        None = "none",
        /// PATH, HOME, the user, the locale and the temp dirs
        /// ([`CORE_VARS`](crate::CORE_VARS)).
        #[default]
        Core = "core",
        /// Every variable, API keys included (Claude Code's way).
        All = "all",
    }
}

haest_core::word_enum! {
    /// What a control socket lets a program on this machine do: the
    /// `control_socket` setting. Off, it is not opened at all. haest may add
    /// a level in a minor release, as the transport's grants grow.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum ControlSocket ("control_socket") {
        /// No socket.
        #[default]
        Off = "off",
        /// Read the conversation: its stream, a snapshot, the history.
        Watch = "watch",
        /// Read it and drive it: turns, interrupts, changes, approval answers.
        Command = "command",
    }
}

haest_core::word_enum! {
    /// What a broker may do over the link: the `broker_access` setting.
    /// haest may add a level in a minor release, as the transport's grants
    /// grow.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum BrokerAccess ("broker_access") {
        /// Read the conversation: its stream, a snapshot, the history.
        #[default]
        Watch = "watch",
        /// Read it and drive it: turns, interrupts, changes, approval answers.
        Command = "command",
    }
}

haest_core::word_enum! {
    /// How the model's answer shows on a terminal: the `markdown` setting.
    /// Whatever it says, a file gets the model's text byte for byte, a pipe
    /// that text with what a terminal acts on (control characters, ones
    /// that reorder text) as escapes, and a `--json` stream its JSON. haest
    /// may add a mode in a minor release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum Markdown ("markdown") {
        /// Drawn as markdown when stdout is a terminal that draws (not
        /// `TERM=dumb`): tables, code blocks, lists, headings, emphasis and
        /// links.
        #[default]
        Auto = "auto",
        /// Never drawn: a terminal gets what a pipe gets.
        Off = "off",
    }
}

haest_core::word_enum! {
    /// Whether a line on stderr says what a running turn does (thinking,
    /// the tool call that runs) and for how long: the `spinner` setting. It
    /// changes no run, no file and no pipe. haest may add a mode in a minor
    /// release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum Spinner ("spinner") {
        /// Drawn when stderr is a terminal that is not dumb, stdout is the
        /// terminal or a file, and the run is not `--json` or `--stdio`.
        #[default]
        Auto = "auto",
        /// Never drawn.
        Off = "off",
    }
}

haest_core::word_enum! {
    /// Whether haest tells the terminal what it is doing: the `term_status`
    /// setting. A report is an escape sequence on stderr that the terminal
    /// shows where it likes (a tab, a badge), never text on the screen.
    /// haest may add a mode in a minor release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum TermStatus ("term_status") {
        /// Reported when stderr is a terminal that is not dumb, and the run
        /// is not `--json` or `--stdio`: working, waiting for the human,
        /// done, failed (OSC 7501), and a progress bar (OSC 9;4) where the
        /// terminal is known to draw one.
        #[default]
        Auto = "auto",
        /// Never reported.
        Off = "off",
    }
}

haest_core::word_enum! {
    /// How an interactive haest draws itself at a terminal: the `ui`
    /// setting. haest may add a kind in a minor release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum UiMode ("ui") {
        /// Lines: the answer on stdout, the work on stderr, a line editor
        /// for the prompt.
        #[default]
        Line = "line",
        /// A pane at the bottom of the terminal (a composer, a status row,
        /// approval asks and the answer's ANVIL questions), with every
        /// finished line written above it into the terminal's own
        /// scrollback.
        Tui = "tui",
    }
}

haest_core::word_enum! {
    /// When a turn haest did not start for you (a background subagent's or
    /// job's end, another program's message) starts while the interactive
    /// prompt waits for you: the `wake_on_arrival` setting. It changes only
    /// when that turn starts at a terminal, never what it does. haest may add
    /// a mode in a minor release.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum WakeOnArrival ("wake_on_arrival") {
        /// At once, by itself: the prompt gives way to it, and comes back
        /// after it on what was typed (where it cannot, once you press
        /// Enter).
        #[default]
        Auto = "auto",
        /// Once you press Enter, at every prompt.
        Off = "off",
    }
}
