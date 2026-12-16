//! The `[quiet_nudge]` setting (T142, PLAN D103): the user's opt-in and
//! opt-out of the quiet nudge, by model-spec pattern, over the model's own
//! (a catalog row or providers.json entry's `nudgeTextEnd`: Muse models
//! only, T171). A model is nudged when `exclude` does not match it and
//! either `include` matches it or its facts opt it in.

use haest_core::__private::{BadPattern, PatternOf, check_pattern, name_matches};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeMap};

/// The user's say on the quiet nudge, over the model's: `include` opts
/// models in (default none), `exclude` opts them out (default none; it
/// wins). Every other model keeps its own say (`nudgeTextEnd`). Each
/// pattern is a model spec or a prefix ending in `*`
/// (`openrouter:openai/gpt-6.*` too: a spec holds dots), as a
/// `[cache.models."<pattern>"]` key is.
///
/// ```
/// use haest_settings::QuietNudge;
///
/// // Each model's own say (`nudgeTextEnd`): Muse opts in, Claude does not.
/// let (muse, muse_opts_in) = ("openrouter:meta/muse-ember", true);
/// let (claude, claude_opts_in) = ("anthropic:claude-opus-5-5", false);
/// assert!(QuietNudge::default().nudges(muse, muse_opts_in));
/// assert!(!QuietNudge::default().nudges(claude, claude_opts_in));
/// let mine = QuietNudge::default()
///     .with_include(["anthropic:*"])
///     .with_exclude(["openrouter:meta/*"]);
/// assert!(mine.nudges(claude, claude_opts_in), "opted in by include");
/// assert!(!mine.nudges(muse, muse_opts_in), "opted out: exclude wins");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuietNudge {
    /// The models the user opts in, whatever their own say. Default none.
    pub include: Vec<String>,
    /// The models the user opts out, whatever `include` or their own say.
    /// Default none.
    pub exclude: Vec<String>,
}

impl QuietNudge {
    /// The same, opting in the models `patterns` match.
    #[must_use]
    pub fn with_include<S: Into<String>>(mut self, patterns: impl IntoIterator<Item = S>) -> Self {
        self.include = patterns.into_iter().map(Into::into).collect();
        self
    }

    /// The same, opting out the models `patterns` match.
    #[must_use]
    pub fn with_exclude<S: Into<String>>(mut self, patterns: impl IntoIterator<Item = S>) -> Self {
        self.exclude = patterns.into_iter().map(Into::into).collect();
        self
    }

    /// Whether `spec` gets the quiet nudge, its own say (`nudgeTextEnd`)
    /// being `opted_in`: never when `exclude` matches it, else when
    /// `include` matches it or it opted in.
    pub fn nudges(&self, spec: &str, opted_in: bool) -> bool {
        let matches = |patterns: &[String]| patterns.iter().any(|p| name_matches(spec, p));
        !matches(&self.exclude) && (opted_in || matches(&self.include))
    }
}

/// Every key that is not empty (the default), so an untouched table writes
/// nothing.
impl Serialize for QuietNudge {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        for (key, patterns) in [("include", &self.include), ("exclude", &self.exclude)] {
            if !patterns.is_empty() {
                map.serialize_entry(key, patterns)?;
            }
        }
        map.end()
    }
}

/// The table as a file writes it, each pattern checked.
impl<'de> Deserialize<'de> for QuietNudge {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(default, deny_unknown_fields)]
        struct Raw {
            include: Vec<String>,
            exclude: Vec<String>,
        }
        let Raw { include, exclude } = Raw::deserialize(d)?;
        for (key, patterns) in [("include", &include), ("exclude", &exclude)] {
            for pattern in patterns {
                model_pattern(pattern, &format!("{key} \"{pattern}\""))
                    .map_err(de::Error::custom)?;
            }
        }
        Ok(Self { include, exclude })
    }
}

/// Whether `pattern` (named `at` in a refusal) is haest's model-spec
/// pattern: one that is not would match no model, so the setting holding
/// it would quietly do nothing. `[cache.models]` keys are checked here too.
pub(crate) fn model_pattern(pattern: &str, at: &str) -> Result<(), String> {
    match check_pattern(pattern, PatternOf::Models) {
        Ok(()) => Ok(()),
        Err(BadPattern::Empty) => Err(format!("{at}: an empty pattern matches no model")),
        Err(BadPattern::List) => Err(format!(
            "{at} is a list, and a pattern is one model spec or one prefix: no spec holds a `,` or a space"
        )),
        // Not a pattern, and a refusal newer than this match.
        Err(_) => Err(format!(
            "{at} is not haest's pattern: a model spec (`anthropic:claude-opus-5-5`) or a prefix ending in `*` (`openrouter:google/*`); a regular expression is not read, and `*` only ends a prefix"
        )),
    }
}
