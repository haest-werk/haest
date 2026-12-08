//! Which built-in tools work on the workspace, and so when the workspace's
//! limits belong in the system prompt. Each tool's own line for the prompt's
//! tool guide is its [`Tool::prompt_guide`](haest_core::Tool::prompt_guide).

/// The built-in tools that work on files by path. [`touches_workspace`]
/// goes by them, and a host lists them among the tools a Code program may
/// always call.
pub const FILE_TOOLS: [&str; 5] = ["Read", "Write", "Edit", "Grep", "Glob"];

/// Whether a call offered `tool_names` can touch the workspace (Bash or a
/// file tool): only then does the workspace's own note
/// ([`Workspace::prompt_note`](haest_core::Workspace::prompt_note), a
/// sandbox's limits) belong in its prompt.
///
/// ```
/// use haest_tools::touches_workspace;
///
/// assert!(touches_workspace(&["WebFetch", "Edit"]));
/// assert!(!touches_workspace(&["WebFetch"]));
/// ```
pub fn touches_workspace(tool_names: &[impl AsRef<str>]) -> bool {
    tool_names
        .iter()
        .map(AsRef::as_ref)
        .any(|t| t == "Bash" || FILE_TOOLS.contains(&t))
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use haest_core::{
        ToolSource,
        deferred_tools::{DeferMode, ToolDeferral},
        skills::InlineSkills,
        task_board::TaskBoard,
    };
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::{
        AgentDirectory, AgentError, AgentMessage, AgentRef, AgentToolOptions, BashOptions,
        BuiltinOptions, DeferredTools, GenerateImageOptions, GenerateImageTool, JobHub,
        SkillToolOptions, SpawnInput, SpawnOutcome, WebSearchTool, agent_tools, builtin_tools,
        inbox,
    };

    struct Nowhere;

    #[async_trait]
    impl AgentDirectory for Nowhere {
        async fn spawn(
            &self,
            _: &AgentRef,
            _: SpawnInput,
            _: &CancellationToken,
        ) -> Result<SpawnOutcome, AgentError> {
            Ok(SpawnOutcome::new("", 0.0))
        }
        fn deliver(&self, _: AgentMessage) -> Result<String, AgentError> {
            Ok(String::new())
        }
        fn stop(&self, _: &str) -> bool {
            false
        }
    }

    /// T81: a tool with no line of its own is one the system prompt never
    /// teaches, and the model reaches for whatever the guide does name. Every
    /// tool this crate offers says when to use it, ToolSearch and CallTool
    /// included.
    #[tokio::test]
    async fn every_tool_this_crate_offers_says_when_to_use_it() {
        let opts = BuiltinOptions::new()
            .with_bash(
                BashOptions::default()
                    .with_jobs(JobHub::new(inbox::NoInbox))
                    .with_monitor(true),
            )
            .with_tasks(TaskBoard::default())
            .with_skill(SkillToolOptions::new(InlineSkills::default()));
        let mut tools = builtin_tools(opts);
        tools.extend(agent_tools(
            Nowhere,
            AgentRef::main(),
            AgentToolOptions::default(),
        ));
        tools.push(GenerateImageTool::new(GenerateImageOptions::new("k")));
        tools.push(WebSearchTool::new("k"));
        for mode in [DeferMode::Grow, DeferMode::Proxy] {
            let deferral = ToolDeferral::new(mode).deferring_all_except(Vec::<String>::new());
            tools.extend(DeferredTools::new(tools.clone(), deferral).tools());
        }
        let untaught: Vec<_> = tools
            .iter()
            .filter(|t| t.prompt_guide().is_none_or(|l| l.trim().is_empty()))
            .map(|t| t.name().to_string())
            .collect();
        assert!(untaught.is_empty(), "no guide line: {untaught:?}");
    }

    #[test]
    fn bash_and_the_file_tools_touch_the_workspace_and_nothing_else_does() {
        for touches in [&["Bash"][..], &["Glob"], &["WebFetch", "Edit"]] {
            assert!(touches_workspace(touches), "{touches:?}");
        }
        for not in [&[][..], &["WebFetch", "mcp__gh__search"]] {
            assert!(!touches_workspace(not), "{not:?}");
        }
    }
}
