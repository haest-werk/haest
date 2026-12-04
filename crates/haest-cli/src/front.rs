//! Which front end a run's answers go to, settled once from how it was
//! started: whether it may draw the TUI's pane, and which ANVIL blocks the
//! model is taught, both follow from it.

use haest::settings::AnvilKinds;

/// The front end a run's answers go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Front {
    /// The REPL at this terminal, in lines or the pane: it asks each ANVIL
    /// block once the turn has ended.
    Terminal,
    /// A background session's own process: a terminal attaches to it
    /// (`haest attach`), and a broker link's view draws the blocks.
    Background,
    /// `--stdio`: a parent program drives the conversation.
    Stdio,
    /// `--json`: a program reads the frames.
    Json,
    /// `-p`, or a prompt read from a stdin that is not a terminal: the run
    /// ends with its answer.
    Print,
    /// An editor over ACP (`haest acp`).
    Acp,
}

impl Front {
    /// The name a note gives a run that always draws lines; None for the
    /// REPL, which may draw the pane.
    pub(crate) fn always_lines(self) -> Option<&'static str> {
        match self {
            Self::Terminal => None,
            Self::Background => Some("a background session"),
            Self::Stdio => Some("--stdio"),
            Self::Json => Some("--json"),
            Self::Print => Some("-p"),
            Self::Acp => Some("haest acp"),
        }
    }

    /// The ANVIL kinds the model is taught here, of the `asked` ones (the
    /// `anvil` setting). The setting names what the front end answers, so
    /// it stands where one can: the REPL, a background session (a terminal
    /// that attaches, a broker link's view), and the program driving
    /// `--stdio` or reading `--json`, which set it for themselves. None
    /// where nobody can answer a block in the run: a print run ends with its
    /// answer, and no ACP client draws a block. This is the one place it is
    /// decided: the settings the runtime is built from carry the result, so
    /// the subagents and what the conversation reports it offers say the
    /// same.
    pub(crate) fn anvil(self, asked: AnvilKinds) -> AnvilKinds {
        match self {
            Self::Terminal | Self::Background | Self::Stdio | Self::Json => asked,
            Self::Print | Self::Acp => AnvilKinds::NONE,
        }
    }
}
