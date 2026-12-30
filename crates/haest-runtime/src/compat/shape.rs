//! The rest of the interactive Claude Code request shape: headers, body
//! fields and cache timing. The provider adapter merges these after its own
//! defaults, so a compat request carries Claude Code's wire surface without
//! the loop learning Anthropic's dialect.

use haest_core::{
    cache::{CachePlan, CacheTtl},
    context::{PromptInputs, PromptSections},
    provider::{Effort, ProviderRequestShape},
};
use serde_json::{Map, Value, json};

use super::{ClaudeModel, prompt};

/// The beta set the interactive client sends on a normal first request, in
/// its order. The tool-change beta is added by the adapter when a request
/// actually carries a tool change.
const INTERACTIVE_BETAS: [&str; 13] = [
    "claude-code-20250219",
    "oauth-2025-04-20",
    "interleaved-thinking-2025-05-14",
    "context-management-2025-06-27",
    "per-turn-control-2026-07-01",
    "mid-conversation-tool-changes-2026-07-01",
    "thinking-token-count-2026-05-13",
    "advanced-tool-use-2025-11-20",
    "effort-2025-11-24",
    "dangerous-tool-use-2026-09-03",
    "thinking-display-updates-2026-08-18",
    "afk-mode-2026-01-31",
    "extended-cache-ttl-2025-04-11",
];

/// `model`'s compat request shape for this call. `effort` is the effort the
/// loop fitted to the model: absent is Claude Code's default `medium`.
pub(super) fn request_shape(
    model: ClaudeModel,
    inputs: &PromptInputs,
    sections: &PromptSections,
    effort: Option<Effort>,
    deferred_tools: &[String],
) -> ProviderRequestShape {
    let mut extra_body = Map::new();
    extra_body.insert(
        "context_management".into(),
        json!({"edits": [{"type": "clear_thinking_20251015", "keep": "all"}]}),
    );
    let level = match effort {
        Some(Effort::Off) => None,
        Some(other) => Some(other.as_str()),
        None => Some(Effort::Medium.as_str()),
    };
    if let Some(level) = level {
        extra_body.insert(
            "thinking".into(),
            json!({"type": "adaptive", "display": "updates"}),
        );
        extra_body.insert("output_config".into(), json!({"effort": level}));
    }
    let mut shape = ProviderRequestShape::new();
    shape.system_blocks = Some(prompt::blocks(model, inputs, sections));
    shape.extra_body = extra_body;
    shape.extra_messages = vec![environment_message(sections, level, deferred_tools)];
    shape.extra_headers = headers();
    shape.cache_system = Some(CacheTtl::OneHour);
    // Claude Code's first request caches the system blocks and the final
    // environment message, both for an hour, and neither the tools nor the
    // ordinary history: the cache policy's tools/history breakpoints are off.
    shape.cache_plan = Some(CachePlan::none().with_system(CacheTtl::OneHour));
    shape
}

/// Claude Code's `system`-role environment message, carrying haest's real
/// environment and a one-hour cache breakpoint.
fn environment_message(
    sections: &PromptSections,
    effort: Option<&str>,
    deferred_tools: &[String],
) -> Value {
    let mut text = sections.environment.clone();
    if !deferred_tools.is_empty() {
        text.push_str(
            "\n\nThe following deferred tools are now available via ToolSearch. Their schemas are NOT loaded — calling them directly will fail with InputValidationError. Use ToolSearch with query \"select:<name>[,<name>...]\" to load tool schemas before calling them:\n",
        );
        text.push_str(&deferred_tools.join("\n"));
    }
    let mut message = json!({
        "role": "system",
        "content": [{
            "type": "text",
            "text": text,
            "cache_control": {"type": "ephemeral", "ttl": "1h"},
        }],
    });
    if let Some(effort) = effort {
        message["output_config"] = json!({"effort": effort});
    }
    message
}

fn headers() -> Vec<(String, String)> {
    vec![
        ("anthropic-beta".into(), INTERACTIVE_BETAS.join(",")),
        (
            "user-agent".into(),
            "claude-cli/2.1.354 (external, cli)".into(),
        ),
        ("x-stainless-arch".into(), "arm64".into()),
        ("x-stainless-lang".into(), "js".into()),
        ("x-stainless-os".into(), "MacOS".into()),
        ("x-stainless-package-version".into(), "0.128.0".into()),
        ("x-stainless-retry-count".into(), "0".into()),
        ("x-stainless-runtime".into(), "node".into()),
        ("x-stainless-runtime-version".into(), "v26.12.1".into()),
        ("x-stainless-timeout".into(), "600".into()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> PromptInputs {
        PromptInputs {
            tool_names: vec!["Read".into()],
            ..Default::default()
        }
    }

    #[test]
    fn compat_shape_carries_interactive_headers_and_body_fields() {
        let p = inputs();
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            None,
            &[],
        );
        assert_eq!(shape.cache_system, Some(CacheTtl::OneHour));
        assert_eq!(
            shape.cache_plan,
            Some(CachePlan::none().with_system(CacheTtl::OneHour))
        );
        assert_eq!(
            shape.extra_body["output_config"],
            json!({"effort": "medium"})
        );
        assert_eq!(
            shape.extra_body["thinking"],
            json!({"type": "adaptive", "display": "updates"})
        );
        assert!(shape.extra_body.contains_key("context_management"));
        assert_eq!(shape.extra_messages[0]["role"], "system");
        assert_eq!(
            shape.extra_messages[0]["content"][0]["cache_control"]["ttl"],
            "1h"
        );
        let headers: std::collections::HashMap<_, _> = shape.extra_headers.into_iter().collect();
        assert_eq!(headers["user-agent"], "claude-cli/2.1.354 (external, cli)");
        assert_eq!(headers["x-stainless-runtime"], "node");
        assert!(headers["anthropic-beta"].starts_with("claude-code-20250219,oauth-2025-04-20,"));
    }

    #[test]
    fn an_explicit_off_leaves_thinking_to_the_provider() {
        let p = inputs();
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            Some(Effort::Off),
            &[],
        );
        assert!(!shape.extra_body.contains_key("thinking"));
        assert!(!shape.extra_body.contains_key("output_config"));
        assert!(shape.extra_messages[0].get("output_config").is_none());
    }

    #[test]
    fn an_explicit_effort_replaces_the_default() {
        let p = inputs();
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            Some(Effort::High),
            &[],
        );
        assert_eq!(shape.extra_body["output_config"], json!({"effort": "high"}));
    }

    #[test]
    fn the_shape_has_no_identity_or_device_fields() {
        let p = inputs();
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            None,
            &[],
        );
        let text = serde_json::to_string(&shape.extra_body).unwrap();
        assert!(!text.contains("user_id"));
        assert!(!text.contains("metadata"));
        assert!(!text.contains("safeguards"));
        assert_eq!(shape.system_blocks.as_ref().map(Vec::len), Some(2));
    }

    #[test]
    fn deferred_tools_are_listed_in_the_environment_message() {
        let p = inputs();
        let deferred = vec!["Monitor".to_string(), "WebFetch".to_string()];
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            None,
            &deferred,
        );
        let text = shape.extra_messages[0]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(text.contains("The following deferred tools are now available via ToolSearch"));
        assert!(text.contains("Monitor\nWebFetch"));
    }

    #[test]
    fn identity_is_a_separate_block_from_the_body() {
        let p = inputs();
        let shape = request_shape(
            ClaudeModel::Sonnet55,
            &p,
            &PromptSections::new(&p),
            None,
            &[],
        );
        let blocks = shape.system_blocks.unwrap();
        assert_eq!(blocks[0], super::super::CLAUDE_CODE_IDENTITY);
        assert!(blocks[1].starts_with("You are an agent working with the user"));
        assert!(!blocks[1].starts_with(super::super::CLAUDE_CODE_IDENTITY));
    }
}
