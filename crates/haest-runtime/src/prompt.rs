//! The system prompt: [`RuntimePrompt`] and [`AgentPrompt`].

use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use haest_core::{
    SystemPrompt, ToolRef, ToolSourceRef, Workspace,
    context::{
        InstructionOptions, PromptInputs, PromptSections, build_system_prompt, current_git_branch,
        find_instruction_files, tool_guide,
    },
    fs::FsRef,
    now_ms,
    provider::{Effort, ProviderRequestShape},
    session::iso_utc,
    skills::{SkillOptions, Skills},
};
use haest_settings::{CompatMode, Settings};
use haest_tools::{InstructionFiles, touches_workspace};

use crate::{RuntimeHooks, compat::Compat};

/// Which instruction files the `context` setting asks for (AGENTS.md,
/// CLAUDE.md and their kin), looked for from `cwd` and `home`: what
/// `find_instruction_files` takes.
pub(crate) fn instruction_options(s: &Settings) -> InstructionOptions {
    InstructionOptions {
        cwd: s.cwd.clone(),
        home: s.home.clone(),
        claude_dir: claude_dir(s),
        sources: s.context,
    }
}

/// Which skill dirs the `skills` setting asks for, under `cwd` and `home`,
/// with `~/.claude` as Claude Code's user dir (its skills and its plugin
/// list): what `SkillScanRoots::find` takes.
pub(crate) fn skill_options(s: &Settings) -> SkillOptions {
    SkillOptions {
        cwd: s.cwd.clone(),
        home: s.home.clone(),
        claude_dir: claude_dir(s),
        sources: s.skills,
    }
}

/// Claude Code's user dir: `~/.claude`.
fn claude_dir(s: &Settings) -> PathBuf {
    s.home.join(".claude")
}

/// The system prompt's parts that every agent of the conversation shares, and
/// how to build one for a given model and tool list ([`build`](Self::build)).
///
/// The prompt is built before every model call: instruction files are read
/// fresh (an edited AGENTS.md takes effect on the next call), the tool names
/// are the list this call advertises; skills are the list found at start or at
/// the last /skills, in the prompt only with `skill_catalog`. Main and every
/// subagent build it the same way, each naming its OWN model and tools.
///
/// Wrap it in an [`AgentPrompt`] to give an agent its prompt.
pub(crate) struct RuntimePrompt {
    /// Where the instruction files are read from.
    fs: FsRef,
    /// Its settings say which instruction files to read (`context`) and
    /// whether the skill list goes in (`skill_catalog`).
    hooks: RuntimeHooks,
    /// The skills found; listed in the prompt with `skill_catalog` on.
    skills: Skills,
    /// Everything but the instructions, skills, tools and model, fixed for the process.
    base: PromptInputs,
    /// The host's template, rendered in place of the built-in prompt.
    #[cfg(feature = "prompt")]
    template: Option<Template>,
    /// The compat shape, chosen once for the conversation's starting model.
    /// None: haest's own prompt, either because compat is off or the model
    /// has no snapshot.
    compat: Option<Compat>,
    /// The requested mode, so an unsupported starting model warns once.
    compat_mode: CompatMode,
    /// Whether an unsupported compat model was already reported. The prompt
    /// is rebuilt every call; the human hears it once.
    compat_warned: AtomicBool,
}

/// The host's template, and the last render error the human was told.
#[cfg(feature = "prompt")]
struct Template {
    template: haest_prompt::PromptTemplate,
    warned: std::sync::Mutex<String>,
}

impl RuntimePrompt {
    /// The parts fixed for the process; the model and tools are per agent.
    ///
    /// Reads them once, now: the identity text (`system_prompt`), the working
    /// dir, the platform, today's date, the git branch, the workspace's own
    /// note, `append_system_prompt`.
    pub(crate) async fn new(
        hooks: &RuntimeHooks,
        fs: &FsRef,
        skills: &Skills,
        workspace: &dyn Workspace,
    ) -> Self {
        let s = hooks.settings();
        let note = workspace.prompt_note();
        let base = PromptInputs {
            identity: s.system_prompt.clone(),
            cwd: s.cwd.to_string_lossy().into_owned(),
            platform: platform(),
            date: iso_utc(now_ms())[..10].to_string(),
            git_branch: current_git_branch(fs.as_ref(), &s.cwd).await,
            workspace_note: (!note.trim().is_empty()).then_some(note),
            append_system_prompt: s.append_system_prompt.clone(),
            ..Default::default()
        };
        Self {
            fs: fs.clone(),
            hooks: hooks.clone(),
            skills: skills.clone(),
            base,
            #[cfg(feature = "prompt")]
            template: None,
            compat: None,
            compat_mode: CompatMode::Off,
            compat_warned: AtomicBool::new(false),
        }
    }

    /// Fix the conversation's compat shape, chosen from its starting model.
    /// A later `/model` keeps this shape: one conversation has one request
    /// surface, and a new model's snapshot is a new conversation.
    pub(crate) fn with_compat(mut self, mode: CompatMode, compat: Option<Compat>) -> Self {
        self.compat = compat;
        self.compat_mode = mode;
        self
    }

    /// The same, rendering `template` (None: the built-in prompt).
    #[cfg(feature = "prompt")]
    pub(crate) fn with_template(mut self, template: Option<haest_prompt::PromptTemplate>) -> Self {
        self.template = template.map(|template| Template {
            template,
            warned: std::sync::Mutex::default(),
        });
        self
    }

    /// The host's template rendered for `p` and `tools`; None without one,
    /// or when the render failed (the human is told each new error).
    #[cfg(feature = "prompt")]
    fn render(&self, p: &PromptInputs, tools: &[ToolRef]) -> Option<String> {
        use haest_core::catalog::ModelFacts;

        let t = self.template.as_ref()?;
        let model = self.hooks.model_info(&p.model_spec);
        let context = haest_prompt::PromptContext::new(p, tools, model.as_ref());
        let err = match t.template.render(&context) {
            Ok(text) => return Some(text),
            Err(e) => e.to_string(),
        };
        let fresh = {
            // Held only to compare and store a string: nothing in it panics.
            let mut warned = t
                .warned
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let fresh = *warned != err;
            if fresh {
                warned.clone_from(&err);
            }
            fresh
        };
        if fresh {
            self.hooks.warn(&format!(
                "The system prompt template failed ({err}); haest's built-in prompt is used until it renders."
            ));
        }
        None
    }

    /// The dynamic prompt inputs for an agent on `model` offered `tools`:
    /// the tool guide, the workspace note, the instruction files read again
    /// now, the skill list, and the agent's own `prompt_note` before the
    /// host's appended text.
    async fn prepare(
        &self,
        model: String,
        tools: &[ToolRef],
        prompt_note: Option<&str>,
        files: InstructionFiles,
    ) -> PromptInputs {
        let s = self.hooks.settings();
        let mut p = self.base.clone();
        if let Some(note) = prompt_note {
            let host = p.append_system_prompt.take();
            let both = [Some(note), host.as_deref()].into_iter().flatten();
            p.append_system_prompt = Some(both.collect::<Vec<_>>().join("\n\n"));
        }
        p.model_spec = model;
        let compat = self.compat;
        // Compat's operational tail teaches the compat tools this call
        // offers, including any loaded through ToolSearch: haest's
        // tool_guidance setting is about haest's own guide, not this surface.
        p.tool_guide = tool_guide(&guided(tools, s.tool_guidance || compat.is_some()));
        p.tool_names = tools.iter().map(|t| t.name().to_string()).collect();
        if !touches_workspace(&p.tool_names) {
            p.workspace_note = None;
        }
        if files == InstructionFiles::Keep {
            p.instructions =
                find_instruction_files(self.fs.as_ref(), &instruction_options(s)).await;
        }
        if s.skill_catalog {
            p.skills = self.skills.list();
        }
        p
    }

    /// The system prompt for an agent on `model` offered `tools`: the fixed
    /// parts, the tools' own guide lines, the workspace's note when a tool
    /// can touch it, the instruction files read again now, the skill list
    /// with `skill_catalog` on, and the agent's own `prompt_note` before the
    /// host's appended text. With a template, the template's rendering of
    /// them. `files` says whether the instruction files are in; the rest
    /// stays either way.
    pub(crate) async fn build(
        &self,
        model: String,
        tools: &[ToolRef],
        prompt_note: Option<&str>,
        files: InstructionFiles,
    ) -> String {
        let p = self.prepare(model, tools, prompt_note, files).await;
        let compat = self.compat;
        #[cfg(feature = "prompt")]
        if let Some(text) = self.render(&p, tools) {
            return text;
        }
        if let Some(compat) = compat {
            return compat.prompt(&p, &PromptSections::new(&p));
        }
        if compat.is_none() && self.compat_mode == CompatMode::ClaudeCode {
            self.warn_compat(&p.model_spec);
        }
        build_system_prompt(&p)
    }

    /// The compat wire shape for this agent's next call; the provider's
    /// normal shape when compat is off or the model has no snapshot.
    async fn request_shape(
        &self,
        model: String,
        tools: &[ToolRef],
        prompt_note: Option<&str>,
        files: InstructionFiles,
        effort: Option<Effort>,
        deferred_tools: &[String],
    ) -> ProviderRequestShape {
        let Some(compat) = self.compat else {
            return ProviderRequestShape::default();
        };
        let p = self.prepare(model, tools, prompt_note, files).await;
        compat.request_shape(&p, &PromptSections::new(&p), effort, deferred_tools)
    }

    /// Say once that this model has no compat snapshot. The prompt is built
    /// before every call, so an unconditional warning would spam the human.
    fn warn_compat(&self, model: &str) {
        if self.compat_warned.swap(true, Ordering::Relaxed) {
            return;
        }
        self.hooks.warn(&format!(
            "compat = \"claude-code\" has no prompt snapshot for {model}; haest's own prompt is used for this call."
        ));
    }
}

/// One agent's prompt: its model (None = the conversation's current one) and
/// the tools its next call advertises. Wrap it in the mods' `ModSystemPrompt`.
///
/// It is a [`SystemPrompt`]: the loop asks it before every model call.
pub(crate) struct AgentPrompt {
    /// The parts every agent shares.
    pub(crate) prompt: Arc<RuntimePrompt>,
    /// The model the prompt names; None = the conversation's current one
    /// ([`RuntimeHooks::model_spec`]), as for main.
    pub(crate) model_spec: Option<String>,
    /// The agent's tools: the prompt names the ones its next call offers.
    pub(crate) tools: ToolSourceRef,
    /// What this agent's prompt says that no other's does: main's history
    /// file and meter ([`RuntimeHooks::prompt_note`]).
    pub(crate) prompt_note: Option<String>,
    /// Whether the instruction files are in (a subagent's `omit_context`,
    /// T157): everything else stays.
    pub(crate) files: InstructionFiles,
}

#[async_trait]
impl SystemPrompt for AgentPrompt {
    async fn system_prompt(&self) -> String {
        let model = self
            .model_spec
            .clone()
            .unwrap_or_else(|| self.prompt.hooks.model_spec());
        let tools = self.tools.tools();
        (self.prompt)
            .build(model, &tools, self.prompt_note.as_deref(), self.files)
            .await
    }

    async fn request_shape(&self, effort: Option<Effort>) -> ProviderRequestShape {
        let model = self
            .model_spec
            .clone()
            .unwrap_or_else(|| self.prompt.hooks.model_spec());
        let tools = self.tools.tools();
        // ToolSearch's description is Claude's static one, so the deferred
        // names it would have listed live in the environment message,
        // where Claude puts them too.
        let advertised: HashSet<&str> = tools.iter().map(|t| t.name()).collect();
        let mut seen = HashSet::new();
        let deferred: Vec<String> = self
            .tools
            .callable()
            .iter()
            .map(|t| t.name().to_string())
            .filter(|name| !advertised.contains(name.as_str()) && seen.insert(name.clone()))
            .collect();
        (self.prompt)
            .request_shape(
                model,
                &tools,
                self.prompt_note.as_deref(),
                self.files,
                effort,
                &deferred,
            )
            .await
    }
}

/// The built-in tools whose tool guide line is new since haest 0.8.0 (T81):
/// with `tool_guidance` off their lines stay out of the guide. Any other
/// tool's line, a host's or a mod's too, is in it either way.
pub(crate) const GUIDED_ONLY: [&str; 13] = [
    "Monitor",
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "Agent",
    "SendMessage",
    "TaskStop",
    "ToolSearch",
    "WebFetch",
    "WebSearch",
    "Skill",
    "GenerateImage",
];

/// The tools whose lines make the system prompt's tool guide: all of them
/// with `tool_guidance` on; with it off all but [`GUIDED_ONLY`], so the
/// guide reads as haest 0.8.0's (PLAN D22).
fn guided(tools: &[ToolRef], guidance: bool) -> Vec<ToolRef> {
    let kept = |t: &&ToolRef| guidance || !GUIDED_ONLY.contains(&t.name());
    tools.iter().filter(kept).cloned().collect()
}

/// The platform the system prompt names: Rust's `std::env::consts::OS`, with
/// `macos` as `darwin`, the name most models' training data uses.
fn platform() -> String {
    match std::env::consts::OS {
        "macos" => "darwin".into(),
        os => os.into(),
    }
}

#[cfg(test)]
mod tests {
    use haest_core::fs::MemFs;
    use haest_tools::{BuiltinOptions, builtin_tools};

    use super::*;
    use crate::testkit::hooks;

    #[tokio::test]
    async fn the_tool_guide_and_the_workspace_note_go_only_where_the_tools_reach() {
        const NOTE: &str = "SANDBOX LIMITS";
        let (hooks, _) = hooks(Settings::bare(PathBuf::from("/w"), PathBuf::from("/h")));
        let prompt = RuntimePrompt {
            fs: FsRef::new(MemFs::new()),
            hooks,
            skills: Skills::new(MemFs::new()),
            base: PromptInputs {
                workspace_note: Some(NOTE.into()),
                ..Default::default()
            },
            #[cfg(feature = "prompt")]
            template: None,
            compat: None,
            compat_mode: CompatMode::Off,
            compat_warned: Default::default(),
        };
        let all = builtin_tools(BuiltinOptions::default());
        let only = |name: &str| -> Vec<ToolRef> {
            all.iter().filter(|t| t.name() == name).cloned().collect()
        };
        let read = only("Read");
        let guide = tool_guide(&read).unwrap();
        let with_files = prompt
            .build("m".into(), &read, None, InstructionFiles::Keep)
            .await;
        assert!(with_files.contains(&guide) && with_files.contains(NOTE));
        // No file tool, no workspace note, and no line of Read's.
        let fetch = only("WebFetch");
        let web = prompt
            .build("m".into(), &fetch, None, InstructionFiles::Keep)
            .await;
        let read_line = read[0].prompt_guide().unwrap();
        assert!(!web.contains(&read_line) && !web.contains(NOTE));
    }

    /// A host's tool with a guide line of its own.
    #[derive(Debug)]
    struct HostTool;

    #[async_trait]
    impl haest_core::Tool for HostTool {
        fn name(&self) -> &str {
            "Deploy"
        }
        fn kind(&self) -> &str {
            "host.deploy"
        }
        fn description(&self) -> String {
            "Deploy.".into()
        }
        fn prompt_guide(&self) -> Option<String> {
            Some("Use Deploy to ship.".into())
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({"type": "object", "properties": {}})
        }
        async fn execute(
            &self,
            _: haest_core::tool::JsonMap,
            _: &haest_core::ToolContext,
        ) -> Result<haest_core::ToolOutput, haest_core::ToolError> {
            Ok(haest_core::ToolOutput::text("shipped"))
        }
    }

    /// T81 review V7, V23: a built-in's line that haest 0.8.0's guide did
    /// not have (WebFetch's) is in it only with `tool_guidance` on (PLAN
    /// D22); a host's tool keeps its line either way.
    #[tokio::test]
    async fn the_new_tool_guide_lines_follow_tool_guidance() {
        let all = builtin_tools(BuiltinOptions::default());
        let mut fetch: Vec<ToolRef> = all.into_iter().filter(|t| t.name() == "WebFetch").collect();
        let line = fetch[0].prompt_guide().unwrap();
        fetch.push(ToolRef::new(HostTool));
        let host_line = fetch[1].prompt_guide().unwrap();
        let built = |tool_guidance: bool| {
            let s = Settings {
                tool_guidance,
                ..Settings::bare(PathBuf::from("/w"), PathBuf::from("/h"))
            };
            let prompt = RuntimePrompt {
                fs: FsRef::new(MemFs::new()),
                hooks: hooks(s).0,
                skills: Skills::new(MemFs::new()),
                base: PromptInputs::default(),
                #[cfg(feature = "prompt")]
                template: None,
                compat: None,
                compat_mode: CompatMode::Off,
                compat_warned: Default::default(),
            };
            let fetch = fetch.clone();
            async move {
                prompt
                    .build("m".into(), &fetch, None, InstructionFiles::Keep)
                    .await
            }
        };
        let (off, on) = (built(false).await, built(true).await);
        assert!(!off.contains(&line) && on.contains(&line));
        assert!(off.contains(&host_line) && on.contains(&host_line));
    }

    #[cfg(feature = "prompt")]
    #[tokio::test]
    async fn a_template_renders_the_prompt_and_a_failed_render_falls_back_saying_so_once() {
        use haest_prompt::PromptTemplate;

        let (hooks, ui) = hooks(Settings::bare(PathBuf::from("/w"), PathBuf::from("/h")));
        let fs = FsRef::new(MemFs::new());
        let skills = Skills::new(MemFs::new());
        let workspace = haest_core::ShutWorkspace;
        let new = || RuntimePrompt::new(&hooks, &fs, &skills, &workspace);
        let opus = "anthropic:claude-opus-5-5";

        // The model's facts come from the built-in catalog.
        let source = "{{ model.family }} {{ model.tier }} {{ model.generation }} in {{ cwd }}";
        let template = PromptTemplate::new(source).unwrap();
        let prompt = new().await.with_template(Some(template));
        assert_eq!(
            prompt
                .build(opus.into(), &[], None, InstructionFiles::Keep)
                .await,
            "anthropic opus 5.5 in /w"
        );

        let broken = PromptTemplate::new("{{ nobody_set_this }}").unwrap();
        let prompt = new().await.with_template(Some(broken));
        let built = new()
            .await
            .build(opus.into(), &[], None, InstructionFiles::Keep)
            .await;
        assert_eq!(
            prompt
                .build(opus.into(), &[], None, InstructionFiles::Keep)
                .await,
            built
        );
        assert_eq!(
            prompt
                .build(opus.into(), &[], None, InstructionFiles::Keep)
                .await,
            built
        );
        let warned = ui.warnings();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].contains("system prompt template failed"));
    }

    /// T157: a host's template gets the instruction files' section only
    /// where the files are kept.
    #[cfg(feature = "prompt")]
    #[tokio::test]
    async fn a_template_renders_no_instruction_text_for_a_subagent_that_omits_it() {
        use haest_prompt::PromptTemplate;
        use haest_settings::ContextSources;

        let settings = Settings {
            context: ContextSources {
                agents: true,
                ..ContextSources::NONE
            },
            ..Settings::bare(PathBuf::from("/w"), PathBuf::from("/h"))
        };
        let (hooks, _) = hooks(settings);
        let fs = FsRef::new(MemFs::from_files([("/w/AGENTS.md", "Be terse.")]));
        let skills = Skills::new(MemFs::new());
        let template = PromptTemplate::new("[{{ sections.instructions }}]").unwrap();
        let prompt = RuntimePrompt::new(&hooks, &fs, &skills, &haest_core::ShutWorkspace)
            .await
            .with_template(Some(template));
        let kept = prompt
            .build("m".into(), &[], None, InstructionFiles::Keep)
            .await;
        assert!(kept.contains("Be terse."), "{kept}");
        let omitted = prompt
            .build("m".into(), &[], None, InstructionFiles::Omit)
            .await;
        assert_eq!(omitted, "[]");
    }
}
