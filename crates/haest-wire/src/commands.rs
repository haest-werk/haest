//! [`Commands`]: the slash commands and skills a conversation answers, with
//! what each says of itself, as the `commands` request's reply carries them.

use serde::{Deserialize, Serialize};

use crate::words::{lenient, word_enum};

/// The slash commands and skills a conversation answers, with what each says
/// of itself: the reply to a `commands` request, for a peer's command
/// completion and skill browser. Asked when a peer needs it, never after
/// each turn: a user's skills may say a lot. The text is raw, as the command
/// or the skill file says it (a project's skill may say anything): a peer
/// escapes it for its own display.
///
/// ```
/// use haest_wire::{CommandFrom, CommandInfo, Commands, SkillInfo, SkillSource};
///
/// let model = CommandInfo::new("model", CommandFrom::Haest).with_about("Switch the model");
/// let review = SkillInfo::new("review", SkillSource::User, "Review a diff");
/// let offered = Commands::new([model], [review]);
/// assert_eq!(offered.commands[0].about.as_deref(), Some("Switch the model"));
/// assert!(offered.skills[0].user_invocable);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Commands {
    /// The slash commands a turn's text may start with: haest's own, then
    /// the mods' that none of haest's takes. A skill is one too
    /// ([`skills`](Self::skills)).
    pub commands: Vec<CommandInfo>,
    /// Every skill found, the ones only the model may pick included
    /// ([`SkillInfo::user_invocable`] false); `/<name>` runs one a person
    /// may run.
    pub skills: Vec<SkillInfo>,
}

impl Commands {
    /// These `commands` and `skills`, in the order given.
    pub fn new(
        commands: impl IntoIterator<Item = CommandInfo>,
        skills: impl IntoIterator<Item = SkillInfo>,
    ) -> Self {
        Self {
            commands: commands.into_iter().collect(),
            skills: skills.into_iter().collect(),
        }
    }
}

word_enum! {
    /// Whose a slash command is ([`CommandInfo::from`]). More may come: a
    /// `match` has a `_` arm. In a reply, a word this haest does not know
    /// reads as `mod`: never claimed to be haest's own.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum CommandFrom ("command source", unknown = Mod) {
        /// One of haest's own.
        Haest = "haest",
        /// A mod's (`/plan` is one).
        Mod = "mod",
    }
}

/// One slash command, as [`Commands::commands`] lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CommandInfo {
    /// Its name, without the `/`.
    pub name: String,
    /// What it does, in a line; None (absent) when it says nothing of
    /// itself (a mod's command may not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// What it takes after its name (`provider:model | alias`); None
    /// (absent) when it takes nothing, or does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    /// Whose it is.
    #[serde(deserialize_with = "lenient")]
    pub from: CommandFrom,
}

impl CommandInfo {
    /// The command `name`, `from` haest or a mod, saying nothing of itself.
    pub fn new(name: impl Into<String>, from: CommandFrom) -> Self {
        Self {
            name: name.into(),
            about: None,
            args: None,
            from,
        }
    }

    /// Says what it does, in a line.
    #[must_use]
    pub fn with_about(mut self, about: impl Into<String>) -> Self {
        self.about = Some(about.into());
        self
    }

    /// Says what it takes after its name.
    #[must_use]
    pub fn with_args(mut self, args: impl Into<String>) -> Self {
        self.args = Some(args.into());
        self
    }
}

word_enum! {
    /// Which kind of skill dir a skill was found in ([`SkillInfo::source`]).
    /// More may come: a `match` has a `_` arm. In a reply, a word this haest
    /// does not know reads as `project`: never claimed to be the user's own
    /// or haest's.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum SkillSource ("skill source", unknown = Project) {
        /// The user's own.
        User = "user",
        /// A project's.
        Project = "project",
        /// An installed Claude Code plugin's.
        Plugin = "plugin",
        /// Built into haest, with no file of its own.
        Builtin = "builtin",
    }
}

/// One skill, as [`Commands::skills`] lists it: its `SKILL.md` frontmatter
/// and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SkillInfo {
    /// The name `/<name>` and the model load it by; `plugin:name` for a
    /// plugin's.
    pub name: String,
    /// The kind of dir it came from.
    #[serde(deserialize_with = "lenient")]
    pub source: SkillSource,
    /// The plugin's name, for a plugin's skill; else absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// What it is for; may be empty.
    pub description: String,
    /// A person may run it as a command (`/<name>`): false when its file
    /// says so, and when a command of the same name (haest's or a mod's)
    /// runs in its place.
    pub user_invocable: bool,
    /// The model may pick it on its own when a request matches the
    /// description.
    pub model_invocable: bool,
    /// How to pass it arguments, when it says; else absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    /// The tools it says it needs, when it says; else absent. Recorded, not
    /// enforced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_tools: Option<Vec<String>>,
    /// Its `SKILL.md`, an absolute path (a path not in UTF-8 has each
    /// undecodable byte as U+FFFD); None (absent) for a built-in skill,
    /// which has no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl SkillInfo {
    /// The skill `name` from a `source` dir, for `description`: a person
    /// and the model may both run it; no plugin, argument hint, tool list
    /// or file.
    pub fn new(
        name: impl Into<String>,
        source: SkillSource,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            source,
            plugin: None,
            description: description.into(),
            user_invocable: true,
            model_invocable: true,
            argument_hint: None,
            allowed_tools: None,
            path: None,
        }
    }

    /// Of the plugin `plugin`.
    #[must_use]
    pub fn with_plugin(mut self, plugin: impl Into<String>) -> Self {
        self.plugin = Some(plugin.into());
        self
    }

    /// Whether a person may run it as a command.
    #[must_use]
    pub fn with_user_invocable(mut self, on: bool) -> Self {
        self.user_invocable = on;
        self
    }

    /// Whether the model may pick it on its own.
    #[must_use]
    pub fn with_model_invocable(mut self, on: bool) -> Self {
        self.model_invocable = on;
        self
    }

    /// How to pass it arguments.
    #[must_use]
    pub fn with_argument_hint(mut self, hint: impl Into<String>) -> Self {
        self.argument_hint = Some(hint.into());
        self
    }

    /// The tools it says it needs.
    #[must_use]
    pub fn with_allowed_tools(
        mut self,
        tools: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.allowed_tools = Some(tools.into_iter().map(Into::into).collect());
        self
    }

    /// Its `SKILL.md`, an absolute path.
    #[must_use]
    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}
