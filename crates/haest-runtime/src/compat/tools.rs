//! The compat tool surface: Claude's definitions over haest's tools, in
//! Claude's order, with no field haest cannot honor.

use std::collections::HashSet;

use haest_core::{ToolRef, Tools, tool::ToolOverride};
use haest_tools::BuiltinTool;

mod agent;
mod schema;

use self::agent::BackgroundAgent;
use self::schema::adapt_schema;

use super::snapshot;

/// Tools haest adds beyond Claude's snapshot. They stay out of compat: the
/// surface is Claude's intersection with haest, not haest's extras. A host or
/// mod tool, including MCP tools and plan mode's `ExitPlanMode`, is not in
/// this list and passes through in its own shape.
const HAEST_ONLY_TOOLS: &[&str] = &[
    "GenerateImage",
    "AutomationCreate",
    "AutomationUpdate",
    "AutomationList",
    "AutomationGet",
    "Code",
    "Wait",
    "StopCode",
];

/// Claude tools haest does not implement yet, and haest/print-only tools a
/// Claude description might name. A prompt guide that points at one absent
/// from this conversation is dropped rather than sending the model to a
/// tool it does not have.
const OTHER_TOOLS: &[&str] = &[
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "KillShell",
    "BashOutput",
    "NotebookEdit",
    "ExitPlanMode",
    "EnterPlanMode",
    "GenerateImage",
    "AutomationCreate",
    "AutomationUpdate",
    "AutomationList",
    "AutomationGet",
    "Code",
    "Wait",
    "StopCode",
];

/// Tool names that are also ordinary English words. A bare occurrence
/// ("Claude Code", "Write a bare `@name`") says nothing about the tool, so
/// these count only in an explicit tool reference. The other names are
/// unambiguous and count as whole words.
const AMBIGUOUS_TOOLS: &[&str] = &[
    "Agent", "Bash", "Code", "Edit", "Glob", "Grep", "Monitor", "Read", "Skill", "Wait", "Write",
];

/// Whether a tool is one of haest's own built-ins or runtime tools, not a
/// host/mod tool that compat must pass through.
fn is_haest_tool(name: &str) -> bool {
    BuiltinTool::of(name).is_some() || HAEST_ONLY_TOOLS.contains(&name)
}

/// The snapshot names a tool list holds, plus the host/mod tools compat
/// passes through.
pub(super) fn present_names(tools: &Tools) -> HashSet<String> {
    let mut present: HashSet<String> = snapshot()
        .tools
        .iter()
        .filter(|spec| tools.contains(&spec.name))
        .map(|spec| spec.name.clone())
        .collect();
    for tool in tools.iter() {
        if !is_haest_tool(tool.name()) {
            present.insert(tool.name().to_owned());
        }
    }
    present
}

/// Every compat tool the conversation actually has, in snapshot order, then
/// the host/mod tools compat passes through in their own order.
#[cfg(test)]
pub(super) fn apply(tools: Tools) -> Tools {
    let present = present_names(&tools);
    apply_with_present(tools, present)
}

/// `apply` with the set of compat tools the conversation has, including
/// deferred ones that are not advertised right now. Descriptions may name a
/// deferred tool; dropping those lines because the tool is behind
/// ToolSearch would hide it twice.
pub(super) fn apply_with_present(tools: Tools, present: HashSet<String>) -> Tools {
    let mut out: Vec<ToolRef> = Vec::new();
    for spec in &snapshot().tools {
        let Some(tool) = tools.get(&spec.name).cloned() else {
            continue;
        };
        let tool = if spec.name == "Agent" {
            ToolRef::new(BackgroundAgent(tool))
        } else {
            tool
        };
        let parts = adapt_schema(&spec.name, &spec.input_schema, &tool.parameters());
        // Compat presents Claude's exact tool descriptions, including the
        // ones for tools and fields the adapted schema leaves out. The
        // schema is the executable contract; the description is Claude's
        // user-facing contract, and haest's compat mode mirrors it.
        let mut over = ToolOverride::new(tool.clone())
            .with_description(spec.description.clone())
            .with_parameters(parts.schema);
        if let Some(guide) = tool.prompt_guide()
            && (mentions_missing(&guide, &present)
                || mentions_any(&guide, &parts.removed)
                || mentions_any(&guide, &parts.extra))
        {
            over = over.without_prompt_guide();
        }
        out.push(ToolRef::new(over));
    }
    // MCP, host and mod tools (plan mode's ExitPlanMode among them) are
    // part of the real surface too. Claude sends them after its built-ins;
    // haest keeps their own definitions.
    for tool in tools.iter() {
        if !is_haest_tool(tool.name()) && !out.iter().any(|t| t.name() == tool.name()) {
            out.push(tool.clone());
        }
    }
    Tools::from(out)
}

/// Whether `text` names a tool this conversation does not have.
fn mentions_missing(text: &str, present: &HashSet<String>) -> bool {
    let snapshot_names = snapshot().tools.iter().map(|t| t.name.as_str());
    snapshot_names
        .chain(OTHER_TOOLS.iter().copied())
        .any(|name| !present.contains(name) && mentions_tool(text, name))
}

/// A tool reference: an unambiguous name as a whole word, or an ordinary-word
/// name only where the text is plainly naming the tool.
fn mentions_tool(text: &str, name: &str) -> bool {
    if !AMBIGUOUS_TOOLS.contains(&name) {
        return mentions(text, name);
    }
    let lower = text.to_ascii_lowercase();
    let name_lower = name.to_ascii_lowercase();
    text.contains(&format!("`{name}`"))
        || text.contains(&format!("{name}("))
        || lower.contains(&format!("{name_lower} tool"))
        || [
            "use ",
            "call ",
            "invoke ",
            "via ",
            "hand it to ",
            "hand the plan to ",
            "pass to ",
            "pass it to ",
        ]
        .iter()
        .any(|lead| lower.contains(&format!("{lead}{name_lower}")))
}

fn mentions_any(text: &str, names: &[String]) -> bool {
    names.iter().any(|name| mentions(text, name))
}

/// `word` as a whole token, so `Monitor` does not match `monitoring` and
/// `ws` does not match `news`.
fn mentions(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        let edge = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        !edge(before) && !edge(after)
    })
}

#[cfg(test)]
mod tests;
