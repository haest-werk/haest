//! A host's skills as haest's Skill tool and prompt block read them. Skills on
//! disk (SKILL.md, [`Skills`]) are one source; a host whose skills live
//! elsewhere (a database, a folder of its own, built into the binary) hands
//! them over as [`InlineSkills`] or implements [`SkillSet`] itself.

use std::{
    fmt, io,
    sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard},
};

use async_trait::async_trait;

mod inline;

pub use self::inline::{InlineSkill, InlineSkills, first_of_each_name};
use super::{Skill, load_skill_body};
use crate::fs::FsRef;

/// One skill as the model is offered it: a line of the prompt's list.
///
/// Built with [`SkillCard::new`] and its `with_*` setters, so a field added
/// later breaks no host; its fields read as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SkillCard {
    /// The name the model loads it by.
    pub name: String,
    /// What it is for, in a line.
    pub description: String,
    /// When to load it ("Use when: ..."); empty = not said.
    pub when: String,
    /// Where it comes from, as the list names it ("built in", "from /team/"); None = not named.
    pub origin: Option<String>,
}

impl SkillCard {
    /// The card of the skill `name`, for `description`; it says neither when
    /// to load it nor where it comes from.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            when: String::new(),
            origin: None,
        }
    }

    /// When to load it ("the user asks for a standup").
    #[must_use]
    pub fn with_when(mut self, when: impl Into<String>) -> Self {
        self.when = when.into();
        self
    }

    /// Where it comes from, as the list names it ("built in").
    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }
}

/// Where the Skill tool and the prompt's list get a host's skills.
///
/// haest has two: [`Skills`] (SKILL.md files) and [`InlineSkills`] (held
/// in memory). A host whose skills live elsewhere (a database) implements it.
///
/// # Examples
///
/// ```
/// use haest_core::skills::{InlineSkill, InlineSkills, SkillCard, SkillSet};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> std::io::Result<()> {
/// let card = SkillCard::new("standup", "Write the daily standup")
///     .with_when("the user asks for a standup")
///     .with_origin("built in");
/// let set = InlineSkills::merged([vec![InlineSkill::new(card, "Yesterday, today, blockers.")]]);
///
/// assert_eq!(set.offered()[0].name, "standup");
/// let loaded = set.load("standup", None).await?;
/// assert_eq!(loaded, "Skill standup (built in): Write the daily standup\n\nYesterday, today, blockers.");
/// assert!(set.load("nope", None).await.is_err());
/// # Ok(())
/// # }
/// ```
#[async_trait]
pub trait SkillSet: Send + Sync {
    /// The skills the model may load now, in the order the list shows them
    /// (asked on every call: a set may change mid-conversation).
    fn offered(&self) -> Vec<SkillCard>;
    /// What the model reads when it loads `name`, one of [`Self::offered`];
    /// `args` is what the model passed along, if anything.
    ///
    /// # Errors
    ///
    /// `NotFound` for a name not offered; whatever reading the body fails with.
    async fn load(&self, name: &str, args: Option<&str>) -> io::Result<String>;
}

crate::plug_ref! {
    /// A [`SkillSet`], shared: what the Skill tool reads from.
    pub struct SkillSetRef(dyn SkillSet);
}

pub(super) fn not_found(name: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("no skill named {name}"))
}

/// ` (<origin>)`, or nothing when the card names none.
pub(super) fn origin(c: &SkillCard) -> String {
    c.origin
        .as_ref()
        .map(|o| format!(" ({o})"))
        .unwrap_or_default()
}

/// `\n\nARGUMENTS: a` when the model passed any.
pub(super) fn argument_line(args: Option<&str>) -> String {
    match args.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => format!("\n\nARGUMENTS: {a}"),
        None => String::new(),
    }
}

/// A host's SKILL.md skills, held where every clone sees them: the host
/// replaces the list after a rescan ([`Skills::replace`]), and the Skill tool
/// and the prompt read it on their next call. A [`SkillSet`] over `fs`; cheap
/// to clone.
///
/// Offers only the skills the model may pick; a skill with
/// `disable-model-invocation` cannot be loaded through it either. A load
/// is [`load_skill_body`]. A host's own skills held in memory go beside
/// the files ([`with_builtin`](Self::with_builtin)): a rescan keeps them.
///
/// # Examples
///
/// ```
/// use haest_core::{
///     MemFs,
///     skills::{SkillOptions, SkillSet, SkillSources, Skills, discover_skills},
/// };
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> std::io::Result<()> {
/// let fs = MemFs::from_files([(
///     "/home/me/.claude/skills/release/SKILL.md",
///     "---\nname: release\ndescription: Cut a release\n---\nTag and push.\n",
/// )]);
/// let opts = SkillOptions {
///     cwd: "/home/me/project".into(),
///     home: "/home/me".into(),
///     claude_dir: "/home/me/.claude".into(),
///     sources: SkillSources { claude: true, ..SkillSources::NONE },
/// };
/// let found = discover_skills(&fs, &opts).await;
///
/// let skills = Skills::new(fs);
/// let for_the_tool = skills.clone();
/// assert!(for_the_tool.offered().is_empty());
///
/// // A rescan: every clone (the Skill tool's included) sees the new list.
/// skills.replace(found);
/// assert_eq!(for_the_tool.offered()[0].name, "release");
/// assert!(for_the_tool.load("release", None).await?.ends_with("Tag and push."));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Skills {
    fs: FsRef,
    list: Arc<RwLock<Vec<Skill>>>,
    /// The host's own, beside the files ([`Self::with_builtin`]).
    builtin: Arc<InlineSkills>,
}

impl Skills {
    /// No skills yet, their bodies read from `fs` once there are.
    pub fn new(fs: impl Into<FsRef>) -> Self {
        Self {
            fs: fs.into(),
            list: Arc::default(),
            builtin: Arc::default(),
        }
    }

    /// These skills with `builtin`, the host's own held in memory, beside
    /// the files, listed as [`SkillSource::Builtin`](super::SkillSource::Builtin)
    /// with no path. A file of the same name wins over one of them, so a
    /// person's own skill replaces the host's. [`replace`](Self::replace)
    /// keeps them; they load as [`InlineSkills`] do.
    ///
    /// ```
    /// use haest_core::{
    ///     MemFs,
    ///     skills::{InlineSkill, SkillCard, SkillSet, SkillSource, Skills},
    /// };
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> std::io::Result<()> {
    /// let card = SkillCard::new("standup", "Write the daily standup");
    /// let skills = Skills::new(MemFs::new())
    ///     .with_builtin(vec![InlineSkill::new(card, "Yesterday, today, blockers.")]);
    /// skills.replace(Vec::new());
    ///
    /// assert_eq!(skills.list()[0].source, SkillSource::Builtin);
    /// assert!(skills.load("standup", None).await?.ends_with("blockers."));
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn with_builtin(mut self, builtin: impl Into<InlineSkills>) -> Self {
        self.builtin = Arc::new(builtin.into());
        self
    }

    /// Every skill held, the ones the model may not pick included: the
    /// files, then each built-in one no file's name takes.
    pub fn list(&self) -> Vec<Skill> {
        let files = self.held();
        let own: Vec<Skill> = self.unshadowed(&files).map(builtin_skill).collect();
        files.iter().cloned().chain(own).collect()
    }

    /// The built-in skills no file of `files` takes the name of.
    fn unshadowed<'a>(&'a self, files: &'a [Skill]) -> impl Iterator<Item = &'a InlineSkill> {
        (self.builtin.skills().iter()).filter(|b| !files.iter().any(|s| s.name == b.card.name))
    }

    /// Hold `skills` in place of the list: every clone sees them at once.
    pub fn replace(&self, skills: Vec<Skill>) {
        *self.held_mut() = skills;
    }

    /// The list, to read. Only a clone or a move runs under the lock, so a
    /// poisoned one is a bug here.
    fn held(&self) -> RwLockReadGuard<'_, Vec<Skill>> {
        self.list.read().expect("the skill list lock poisoned")
    }

    /// The list, to replace.
    fn held_mut(&self) -> RwLockWriteGuard<'_, Vec<Skill>> {
        self.list.write().expect("the skill list lock poisoned")
    }
}

impl fmt::Debug for Skills {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<String> = self.list().into_iter().map(|s| s.name).collect();
        f.debug_struct("Skills")
            .field("names", &names)
            .finish_non_exhaustive()
    }
}

/// A built-in skill as [`Skills::list`] lists it: no file, so no path; the
/// model's to load (a host that offers a person the same name offers its
/// own command).
fn builtin_skill(b: &InlineSkill) -> Skill {
    Skill {
        name: b.card.name.clone(),
        source: super::SkillSource::Builtin,
        plugin: None,
        description: b.card.description.clone(),
        user_invocable: false,
        model_invocable: true,
        argument_hint: None,
        allowed_tools: None,
        path: std::path::PathBuf::new(),
    }
}

#[async_trait]
impl SkillSet for Skills {
    fn offered(&self) -> Vec<SkillCard> {
        let files = self.held();
        let mut cards: Vec<SkillCard> = (files.iter())
            .filter(|s| s.model_invocable)
            .map(Skill::card)
            .collect();
        cards.extend(self.unshadowed(&files).map(|b| b.card.clone()));
        cards
    }

    async fn load(&self, name: &str, args: Option<&str>) -> io::Result<String> {
        let (skill, file_named) = {
            let files = self.held();
            let skill = files
                .iter()
                .find(|s| s.model_invocable && s.name == name)
                .cloned();
            (skill, files.iter().any(|s| s.name == name))
        };
        match skill {
            Some(skill) => load_skill_body(&*self.fs, &skill, args).await,
            // A file of the name the model may not pick hides the host's too.
            None if file_named => Err(not_found(name)),
            None => self.builtin.load(name, args).await,
        }
    }
}

/// haest's own intro to the list (`# Skills`): what a skill is, and to load
/// a matching one with the `Skill` tool BEFORE doing the task.
pub const DEFAULT_SKILLS_INTRO: &str = "# Skills\nSkills are packaged instructions for specific tasks. When a task matches a skill below, call the `Skill` tool with its name BEFORE doing the task, then follow what it returns.\n";

/// The system prompt's list: `intro`, then one line per skill, never a body.
/// Empty when there are none.
///
/// A line is `- <name> (<origin>): <description> Use when: <when>`, the
/// origin and the `Use when` part only when the card has them.
pub fn skill_cards_block(intro: &str, cards: &[SkillCard]) -> String {
    if cards.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = cards
        .iter()
        .map(|c| {
            let when = if c.when.is_empty() {
                String::new()
            } else {
                format!(" Use when: {}", c.when)
            };
            format!("- {}{}: {}{when}", c.name, origin(c), c.description)
        })
        .collect();
    format!("{intro}\n{}", lines.join("\n"))
}
