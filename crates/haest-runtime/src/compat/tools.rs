//! The compat tool surface: Claude's definitions over haest's tools, in
//! Claude's order, with no field haest cannot honor.

use std::collections::HashSet;

use haest_core::{ToolRef, Tools, tool::ToolOverride};
use haest_tools::BuiltinTool;

mod agent;
mod schema;

use self::agent::BackgroundAgent;
use self::schema::{SchemaParts, adapt_schema};

use super::{ToolSpec, snapshot};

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
/// Claude description might name. A description that points at one absent
/// from this conversation loses that line rather than sending the model to a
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
        // ToolSearch's description is its live list of deferred tools; the
        // snapshot's is a static pointer to a system message haest does not
        // send. Keep haest's tool, in Claude's slot.
        if spec.name == "ToolSearch" {
            out.push(tool);
            continue;
        }
        let parts = adapt_schema(&spec.name, &spec.input_schema, &tool.parameters(), &present);
        let description = description(spec, &parts, &present, &tool);
        let mut over = ToolOverride::new(tool.clone())
            .with_description(description)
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

/// Claude's description, with the parts this haest cannot honor removed.
fn description(
    spec: &ToolSpec,
    parts: &SchemaParts,
    present: &HashSet<String>,
    tool: &ToolRef,
) -> String {
    let mut text = match spec.name.as_str() {
        // Haest's loop tools are already Claude's shape, but their durability
        // and runtime behavior are haest's own.
        "CronCreate" | "CronDelete" | "CronList" | "ScheduleWakeup" => tool.description(),
        "Glob" => spec.description.replace("oldest first", "newest first"),
        "Bash" => bash_description(&spec.description),
        "Read" => spec
            .description
            .replace(" Reads Jupyter notebooks (.ipynb) as cells with outputs.", ""),
        "Edit" => spec
            .description
            .lines()
            .filter(|line| !line.contains("You must Read the file in this conversation"))
            .collect::<Vec<_>>()
            .join("\n"),
        "Write" => spec.description.replace(
            "When to use: creating a new file, or fully replacing one you've already Read. Overwriting an existing file you haven't Read will fail. For partial changes, use Edit instead.",
            "When to use: creating a new file, or fully replacing one. For partial changes, use Edit instead.",
        ),
        // No WebSocket source in haest's Monitor.
        "Monitor" => {
            let mut text = spec.description.clone();
            if let Some(at) = text.find("\n**ws source**") {
                text.truncate(at);
            }
            text.lines()
                .filter(|line| !line.contains("WebSocket"))
                .collect::<Vec<_>>()
                .join("\n")
        }
        // Haest's SendMessage is local to its agents; Claude's cross-session
        // section describes tools and delivery haest does not have.
        "SendMessage" => {
            let mut text = spec.description.replace(
                "{\"to\": \"researcher\", \"summary\": \"assign task 1\", \"message\": \"start on task #1\"}",
                "{\"to\": \"researcher\", \"message\": \"start on task #1\"}",
            );
            if let Some(at) = text.find("\n## Cross-session") {
                text.truncate(at);
            }
            text
        }
        "Agent" => spec
            .description
            .lines()
            .filter(|line| {
                !line.contains("Available agent types")
                    && !line.contains("subagent_type")
                    && !line.contains("A fork runs")
                    && !line.contains("Each agent type's model")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => spec.description.clone(),
    };
    let lines: Vec<String> = text
        .lines()
        .filter_map(|line| {
            let kept = without_missing(line, present, &parts.removed);
            // Keep the original blank lines; drop only a line the filter
            // emptied, so paragraphs and code blocks keep their shape.
            (line.trim().is_empty() || !kept.trim().is_empty()).then_some(kept)
        })
        .collect();
    text = lines.join("\n");
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text.trim().to_owned()
}

/// Bash's first bullet is Claude Code's persistent-shell contract; haest
/// starts a fresh shell per call. The attribution line belongs to Claude's
/// system reminders, which haest does not send.
fn bash_description(claude: &str) -> String {
    claude
        .lines()
        .filter(|line| !line.starts_with("- End git commit messages"))
        .map(|line| {
            if line.starts_with("- `cd` carries") {
                "- Each call is a fresh shell in the working directory: `cd` does not persist, and shell state (env vars, functions, aliases) does not persist either. Prefer absolute paths.".to_owned()
            } else if line.contains("`run_in_background` runs the command") {
                format!(
                    "{line} A foreground command that runs long may yield to a background job: the call returns its start message and you are told when it exits."
                )
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One line with the sentences that name a missing tool or removed field
/// dropped. A line is usually a bullet of several sentences; removing the
/// whole bullet because one sentence names `Monitor` would hide the rest.
fn without_missing(line: &str, present: &HashSet<String>, removed: &[String]) -> String {
    line.split_inclusive(". ")
        .filter(|sentence| !mentions_missing(sentence, present) && !mentions_any(sentence, removed))
        .collect()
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
