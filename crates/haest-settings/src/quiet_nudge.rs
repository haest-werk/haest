//! The `[quiet_nudge]` setting (T142, PLAN D102): which models get the
//! quiet nudge, by model-spec pattern. A model is nudged when it matches
//! `include` and not `exclude` (`exclude` wins), and the model's facts
//! allow it (a catalog row or providers.json entry's `nudgeTextEnd`).

use haest_core::__private::{BadPattern, PatternOf, check_pattern, name_matches};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeMap};

/// Which models the quiet nudge is for: `include` (default `["*"]`, every
/// model) less `exclude` (default none). Each pattern is a model spec or a
/// prefix ending in `*` (`openrouter:openai/gpt-6.*` too: a spec holds
/// dots), as a `[cache.models."<pattern>"]` key is.
///
/// ```
/// use haest_settings::QuietNudge;
///
/// assert!(QuietNudge::default().nudges("anthropic:claude-opus-5-5"));
/// let only = QuietNudge::default()
///     .with_include(["anthropic:*"])
///     .with_exclude(["anthropic:claude-opus-5-5"]);
/// assert!(only.nudges("anthropic:claude-sonnet-5-5"));
/// assert!(!only.nudges("anthropic:claude-opus-5-5"), "exclude wins");
/// assert!(!only.nudges("openai:gpt-5.5"), "not included");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuietNudge {
    /// The models it is for. Default `["*"]`.
    pub include: Vec<String>,
    /// The models it is not for, whatever `include` says. Default none.
    pub exclude: Vec<String>,
}

impl Default for QuietNudge {
    fn default() -> Self {
        Self {
            include: vec!["*".into()],
            exclude: Vec::new(),
        }
    }
}

impl QuietNudge {
    /// The same, for the models `patterns` match only.
    #[must_use]
    pub fn with_include<S: Into<String>>(mut self, patterns: impl IntoIterator<Item = S>) -> Self {
        self.include = patterns.into_iter().map(Into::into).collect();
        self
    }

    /// The same, never for the models `patterns` match.
    #[must_use]
    pub fn with_exclude<S: Into<String>>(mut self, patterns: impl IntoIterator<Item = S>) -> Self {
        self.exclude = patterns.into_iter().map(Into::into).collect();
        self
    }

    /// Whether the setting lets the nudge reach `spec`: `include` matches it
    /// and `exclude` does not. The model's facts have their say besides.
    pub fn nudges(&self, spec: &str) -> bool {
        let matches = |patterns: &[String]| patterns.iter().any(|p| name_matches(spec, p));
        matches(&self.include) && !matches(&self.exclude)
    }
}

/// Every key that differs from the default, so an untouched table writes
/// nothing and a layer's `include` replaces the default rather than adding
/// to it.
impl Serialize for QuietNudge {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let default = Self::default();
        let mut map = s.serialize_map(None)?;
        if self.include != default.include {
            map.serialize_entry("include", &self.include)?;
        }
        if self.exclude != default.exclude {
            map.serialize_entry("exclude", &self.exclude)?;
        }
        map.end()
    }
}

/// The table as a file writes it, each pattern checked.
impl<'de> Deserialize<'de> for QuietNudge {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(default, deny_unknown_fields)]
        struct Raw {
            include: Vec<String>,
            exclude: Vec<String>,
        }
        impl Default for Raw {
            fn default() -> Self {
                let QuietNudge { include, exclude } = QuietNudge::default();
                Self { include, exclude }
            }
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
