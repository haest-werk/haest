//! Which front end a run's answers go to, settled once from how it was
//! started: whether it may draw the TUI's pane, and which ANVIL blocks the
//! model is taught, both follow from it.

use haest::settings::{AnvilKinds, Settings};

/// The front end a run's answers go to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Front {
    /// The REPL at this terminal, in lines or the pane: it asks each ANVIL
    /// block once the turn has ended.
    Terminal,
    /// A background session's own process. A terminal that attaches
    /// (`haest attach`) draws ANVIL blocks and asks none; `answered`: a
    /// broker link that may answer asks (`broker_access = command`) is
    /// set, and its peer answers them.
    Background { answered: bool },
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
            Self::Background { .. } => Some("a background session"),
            Self::Stdio => Some("--stdio"),
            Self::Json => Some("--json"),
            Self::Print => Some("-p"),
            Self::Acp => Some("haest acp"),
        }
    }

    /// Leaves in `settings.anvil` (the kinds the setting asks for) only
    /// what is answered here. The setting names what the front end answers,
    /// so it stands where something can: the REPL, a background session
    /// with a broker link that answers asks, and the program driving
    /// `--stdio` or reading `--json`, which set it for themselves. None
    /// where nothing answers a block: a print run ends with its answer, no
    /// ACP client draws a block, and a background session with no such
    /// link has only `haest attach`, which draws the blocks and asks none.
    /// This is the one place it is decided: the settings the runtime is
    /// built from carry the result, so the subagents and what the
    /// conversation reports it offers say the same.
    pub(crate) fn anvil(self, settings: &mut Settings) {
        let answered = match self {
            Self::Terminal | Self::Stdio | Self::Json => true,
            Self::Background { answered } => answered,
            Self::Print | Self::Acp => false,
        };
        if !answered {
            settings.anvil = AnvilKinds::NONE;
        }
    }
}
