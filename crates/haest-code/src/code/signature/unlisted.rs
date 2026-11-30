//! Tools a program may call that the catalog does not list one by one
//! ([`UnlistedTools`]), and `describe('prefix*')`, which lists any tools'
//! signatures by pattern.

use haest_core::__private::name_matches;

use super::{Shape, Shapes};

/// Tools a Code program may call that the Code tool's description leaves
/// out of its list, and the one line that stands for them there.
///
/// Every callable tool whose name matches `pattern` (an exact name, or a
/// prefix ending in `*`) leaves the catalog: a program still calls it, finds
/// it in `TOOL_NAMES`, and reads its signature with `describe(pattern)`. The
/// line is made of the pattern and `about` alone, never of the tools, so the
/// description's bytes stay the same while the tools come and go (an MCP
/// server that connects later, tools a deferral holds back from the model).
///
/// ```
/// use haest_code::{CodeTool, UnlistedTools};
/// use haest_core::{Tools, tool::Tool};
///
/// let docs = UnlistedTools::new("mcp__docs__*", "tools of the MCP server docs");
/// let code = CodeTool::new(["Read"], Tools::new()).with_unlisted([docs]);
/// assert!(code.description().contains("describe('mcp__docs__*')"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedTools {
    pattern: String,
    about: String,
}

impl UnlistedTools {
    /// The tools `pattern` matches, which `about` says what they are (the
    /// line reads `<pattern>: <about>; describe('<pattern>') returns their
    /// signatures`).
    pub fn new(pattern: impl Into<String>, about: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            about: about.into(),
        }
    }

    /// The name pattern: an exact name, or a prefix ending in `*`.
    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// What the tools are.
    pub fn about(&self) -> &str {
        &self.about
    }

    pub(crate) fn matches(&self, name: &str) -> bool {
        name_matches(name, &self.pattern)
    }

    fn line(&self) -> String {
        let p = &self.pattern;
        format!(
            "{p}: {}; describe('{p}') returns their signatures",
            self.about
        )
    }
}

/// The description's part after the catalog for `unlisted`: a heading and a
/// line each; empty for none. Made of the groups alone: the same groups give
/// the same bytes, whatever tools are there.
pub(crate) fn unlisted_section(unlisted: &[UnlistedTools]) -> String {
    if unlisted.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = unlisted.iter().map(UnlistedTools::line).collect();
    format!(
        "\n\nCallable too, not listed (TOOL_NAMES has every callable name):\n{}",
        lines.join("\n")
    )
}

/// The text after a pattern's signature lines.
const ONE_WHOLE: &str = "(describe('Name') returns one tool's whole declaration)";

/// Whether two patterns can match the same name.
fn overlap(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('*'), b.trim_end_matches('*'));
    a.starts_with(b) || b.starts_with(a)
}

impl Shapes {
    /// `describe('prefix*')`: the signature line of every callable tool the
    /// pattern matches, in the catalog's order, listed or not, then how to
    /// read one whole. Err when none matches: for an unlisted group's
    /// pattern, that its tools are not here yet.
    pub(crate) fn describe_matching(&self, pattern: &str) -> Result<String, String> {
        let lines: Vec<String> = self
            .ordered()
            .into_iter()
            .filter(|s| name_matches(s.name(), pattern))
            .map(Shape::line)
            .collect();
        if !lines.is_empty() {
            return Ok(format!("{}\n{ONE_WHOLE}", lines.join("\n")));
        }
        Err(
            match self.unlisted.iter().find(|u| overlap(&u.pattern, pattern)) {
                Some(u) => format!(
                    "No callable tool matches {pattern} yet: {} are not here (not connected, or none of them is one Code may call).",
                    u.about
                ),
                None => format!(
                    "No callable tool matches {pattern}. Callable: {}.",
                    self.names().join(", ")
                ),
            },
        )
    }
}
