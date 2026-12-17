//! [`CommandHelp`]: what a mod's slash command says of itself.

/// What a mod's slash command says of itself ([`Mod::command_help`]): what a
/// host shows beside its name in a command list, and the hint for what
/// follows it.
///
/// [`Mod::command_help`]: crate::Mod::command_help
///
/// ```
/// use haest_mods::CommandHelp;
///
/// let help = CommandHelp::new("Say hello").with_args("[name]");
/// assert_eq!((help.about.as_str(), help.args.as_deref()), ("Say hello", Some("[name]")));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct CommandHelp {
    /// What it does, in a line.
    pub about: String,
    /// What it takes after its name; None when it takes nothing.
    pub args: Option<String>,
}

impl CommandHelp {
    /// A command that does `about` and takes nothing after its name.
    pub fn new(about: impl Into<String>) -> Self {
        Self {
            about: about.into(),
            args: None,
        }
    }

    /// Takes `args` after its name.
    #[must_use]
    pub fn with_args(mut self, args: impl Into<String>) -> Self {
        self.args = Some(args.into());
        self
    }
}
