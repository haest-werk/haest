//! A host's skills held in memory ([`InlineSkills`]), and the rule that
//! keeps one skill per name ([`first_of_each_name`]).

use std::io;

use async_trait::async_trait;

use super::{SkillCard, SkillSet, argument_line, not_found, origin};

/// One skill a host holds in memory. Built with [`InlineSkill::new`], so a
/// field added later breaks no host.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct InlineSkill {
    /// How it is listed.
    pub card: SkillCard,
    /// What the model reads when it loads it.
    pub body: String,
}

impl InlineSkill {
    /// The skill `card` lists, whose `body` the model reads when it loads it.
    pub fn new(card: SkillCard, body: impl Into<String>) -> Self {
        Self {
            card,
            body: body.into(),
        }
    }
}

/// A host's skills held in memory, one per name, listed by name. Build it
/// with [`InlineSkills::merged`]; [`Default`] is the empty set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineSkills(Vec<InlineSkill>);

/// One per name, the FIRST of a name wins: pass the most specific list first
/// (a folder's, then the person's, then the built-in ones). Listed by name.
/// For a host that keeps skills of its own type ([`InlineSkills::merged`] is this over cards).
pub fn first_of_each_name<T>(
    lists: impl IntoIterator<Item = Vec<T>>,
    name: impl Fn(&T) -> &str,
) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for s in lists.into_iter().flatten() {
        if !out.iter().any(|had| name(had) == name(&s)) {
            out.push(s);
        }
    }
    out.sort_by(|a, b| super::super::by_name(name(a), name(b)));
    out
}

impl InlineSkills {
    /// One per name, the first of a name wins ([`first_of_each_name`]).
    pub fn merged(lists: impl IntoIterator<Item = Vec<InlineSkill>>) -> Self {
        Self(first_of_each_name(lists, |s| &s.card.name))
    }

    /// The skills, sorted by name.
    pub fn skills(&self) -> &[InlineSkill] {
        &self.0
    }
}

/// One list: one per name, the first of a name wins, listed by name.
impl FromIterator<InlineSkill> for InlineSkills {
    fn from_iter<I: IntoIterator<Item = InlineSkill>>(skills: I) -> Self {
        Self::merged([skills.into_iter().collect()])
    }
}

/// One list, as [`FromIterator`] reads it.
impl From<Vec<InlineSkill>> for InlineSkills {
    fn from(skills: Vec<InlineSkill>) -> Self {
        Self::merged([skills])
    }
}

#[async_trait]
impl SkillSet for InlineSkills {
    fn offered(&self) -> Vec<SkillCard> {
        self.0.iter().map(|s| s.card.clone()).collect()
    }

    /// `Skill <name> (<origin>): <description>`, the arguments, then the body.
    async fn load(&self, name: &str, args: Option<&str>) -> io::Result<String> {
        let s = self
            .0
            .iter()
            .find(|s| s.card.name == name)
            .ok_or_else(|| not_found(name))?;
        let c = &s.card;
        Ok(format!(
            "Skill {}{}: {}{}\n\n{}",
            c.name,
            origin(c),
            c.description,
            argument_line(args),
            s.body
        ))
    }
}
