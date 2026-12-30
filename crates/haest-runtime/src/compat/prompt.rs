//! The compat prompt: Claude Code's captured body with haest's real
//! environment, then haest's operational tail.

use haest_core::context::{PromptInputs, PromptSections};

use super::{CLAUDE_CODE_IDENTITY, ClaudeModel};

/// Render `model`'s snapshot with `sections`' dynamic values.
///
/// Memory is deliberately empty: haest has no memory feature, and a Claude
/// memory path would be a lie. The token-left marker is empty too: haest has
/// no live session token budget to report. The environment is haest's real
/// one, and the tail carries the tools' guide, workspace, instructions,
/// skills, channel and host append text.
pub(super) fn render(
    model: ClaudeModel,
    inputs: &PromptInputs,
    sections: &PromptSections,
) -> String {
    blocks(model, inputs, sections).join("\n\n")
}

/// The compat prompt as the system blocks Claude Code sends: the identity on
/// its own, then the snapshot body with haest's real environment and
/// operational tail. Keeping the identity separate is what lets the provider
/// put a cache breakpoint on each, as Claude Code does.
pub(super) fn blocks(
    model: ClaudeModel,
    inputs: &PromptInputs,
    sections: &PromptSections,
) -> Vec<String> {
    let identity = inputs.identity.as_deref().unwrap_or(CLAUDE_CODE_IDENTITY);
    let body = fill(model.template(), &sections.environment, inputs);
    let tail = [
        &sections.tools,
        &sections.workspace,
        &sections.instructions,
        &sections.skills,
        &sections.channel,
        &sections.append,
    ];
    let rest = std::iter::once(body.as_str())
        .chain(tail.into_iter().map(String::as_str))
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    std::iter::once(identity.to_string())
        .chain((!rest.is_empty()).then_some(rest))
        .collect()
}

/// The template is blank-line separated sections. Replace the dynamic
/// markers, drop empty ones, and keep the captured text byte for byte
/// otherwise. Two session-guidance bullets name features this conversation
/// may not have, so they go when the tool is absent: the Skill tool, and the
/// `! <command>` prompt escape haest does not implement.
fn fill(template: &str, environment: &str, inputs: &PromptInputs) -> String {
    let has_skill = inputs.tool_names.iter().any(|name| name == "Skill");
    template
        .split("\n\n")
        .map(str::trim)
        .filter(|section| !section.is_empty())
        .map(|section| match section {
            "{{MEMORY_SECTION}}" => "",
            "{{ENVIRONMENT_SECTION}}" => environment,
            "{{TOTAL_TOKENS_SECTION}}" => "",
            other => other,
        })
        .map(|section| {
            section
                .lines()
                .filter(|line| {
                    (has_skill || !line.contains("invoke it via Skill"))
                        && !line.contains("they type `! <command>`")
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|section| !section.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_replaced_or_dropped_without_touching_other_text() {
        let template = "first\n\n{{MEMORY_SECTION}}\n\n{{ENVIRONMENT_SECTION}}\n\nlast\n\n{{TOTAL_TOKENS_SECTION}}";
        let inputs = PromptInputs::default();
        assert_eq!(
            fill(template, "# Environment\n- real", &inputs),
            "first\n\n# Environment\n- real\n\nlast"
        );
    }

    #[test]
    fn session_guidance_drops_features_the_conversation_lacks() {
        let template = "# Session-specific guidance\n - If you need the user to run a shell command themselves, suggest they type `! <command>` in the prompt.\n - When the user types `/<skill-name>`, invoke it via Skill. Only use skills listed in the user-invocable skills section — don't guess.\n - Keep this.";
        let without_skill = PromptInputs::default();
        let text = fill(template, "", &without_skill);
        assert!(!text.contains("invoke it via Skill"));
        assert!(!text.contains("! <command>"));
        assert!(text.contains("Keep this."));
        let with_skill = PromptInputs {
            tool_names: vec!["Skill".into()],
            ..Default::default()
        };
        assert!(fill(template, "", &with_skill).contains("invoke it via Skill"));
    }
}
