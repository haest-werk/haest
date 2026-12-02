//! The tools a conversation offers: [`own_tools`], [`WrappedTools`], [`MainTools`].

use std::sync::Arc;

use haest_code::{BackgroundCode, CodeTool, code_tool_names};
use haest_core::{
    __private::openrouter_base_url, KeySource, ToolRef, ToolSourceRef, Tools, skills::Skills,
    task_board::TaskBoard, tool::ToolSource,
};
use haest_mcp::McpHub;
use haest_mods::{ModTools, Mods};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::{
    AgentRef, BuiltinOptions, GenerateImageOptions, GenerateImageTool, SkillToolOptions,
    SubagentHub, builtin_tools_where,
};

use crate::code::CodeSetup;

/// Everything but MCP: the built-ins, task tools, Skill (over the host's Fs:
/// a user skill lives outside any sandbox mount) and GenerateImage.
///
/// The first part of the tools a conversation offers, each only when its
/// setting turns it on: the built-ins `tools` names (Bash with background
/// jobs in the real workspace), the task list, Skill, GenerateImage
/// (`image`), and every connected MCP server's tools (`mcp`); the Code tool
/// over them (`code`); all of it inside the mods' `tool.before` /
/// `tool.after` hooks -- [`WrappedTools`], the list every subagent starts
/// from. Main's list ([`MainTools`]) adds main's agent tools (`agents`), NOT
/// mod-wrapped; the build defers the MCP schemas behind ToolSearch
/// (`deferred_tools`) so a big server does not ride on every call.
///
/// `picked` is the `tools` setting: only the built-ins it names are made.
/// They are built on `base` ([`builtin_options`](crate::caps::builtin_options):
/// Bash's and WebFetch's timeouts, Bash's jobs hub), the task tools work on
/// `board`, Skill offers what `skills` holds when it is called, and
/// GenerateImage is there when `image` is ([`image_options`]).
pub(crate) fn own_tools(
    picked: &BuiltinTools,
    base: BuiltinOptions,
    board: TaskBoard,
    skills: Skills,
    image: Option<GenerateImageOptions>,
) -> Tools {
    let opts = base
        .with_tasks(board)
        .with_skill(SkillToolOptions::new(skills));
    let mut tools = builtin_tools_where(|t| picked.has(t.as_str()), opts)
        .expect("every option a built-in needs is given");
    if let Some(opts) = image {
        tools.push(GenerateImageTool::new(opts));
    }
    tools
}

/// `image` is on, and the host answers no `OPENROUTER_API_KEY`:
/// GenerateImage has no key to call OpenRouter with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("image is on, but the host has no OPENROUTER_API_KEY: no GenerateImage")]
pub(crate) struct NoImageKey;

/// GenerateImage's options: `image` on, over OpenRouter with the key the host
/// answers for `OPENROUTER_API_KEY`. On without one: why there is none.
///
/// None with `image` off. The endpoint is `OPENROUTER_BASE_URL` when the host
/// answers one, and the models are the `image_model` and `image_models`
/// settings'.
///
/// # Errors
///
/// [`NoImageKey`] with `image` on and no `OPENROUTER_API_KEY`.
/// [`build`](crate::build) warns and goes on without GenerateImage.
pub(crate) fn image_options(
    s: &Settings,
    keys: &dyn KeySource,
) -> Result<Option<GenerateImageOptions>, NoImageKey> {
    if !s.image {
        return Ok(None);
    }
    let key = keys.key("OPENROUTER_API_KEY").ok_or(NoImageKey)?;
    let opts = GenerateImageOptions::new(key).with_base_url(openrouter_base_url(keys));
    // Unset, each is the tool's own.
    let model = s
        .image_model
        .clone()
        .unwrap_or_else(|| opts.model().to_string());
    let others = s
        .image_models
        .clone()
        .unwrap_or_else(|| opts.models().to_vec());
    Ok(Some(opts.with_models(model, others)))
}

/// The conversation's own tools and the MCP servers' as they are now (a server
/// that reconnects is picked up on the next call).
struct BaseTools {
    own: Tools,
    mcp: McpHub,
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for BaseTools {
    fn tools(&self) -> Tools {
        let mut all = self.own.tools();
        all.extend(self.mcp.tools());
        all
    }
    fn callable(&self) -> Tools {
        let mut all = self.own.callable();
        all.extend(self.mcp.callable());
        all
    }
}

/// Every tool but the agent tools, inside the mods' hooks.
///
/// A [`ToolSource`]: the conversation's own tools, then every connected MCP
/// server's tools as they are at each call, then the Code tool when `code` is
/// on, all wrapped in the mods' `tool.before` / `tool.after` hooks. Every
/// subagent starts from this list.
pub(crate) struct WrappedTools {
    base: Arc<BaseTools>,
    mods: Mods,
    /// The Code tool's setup; None = no Code tool.
    code: Option<CodeSetup>,
}

impl WrappedTools {
    /// `own` and `mcp`'s tools inside `mods`' hooks. `code`: None = no Code
    /// tool; Some = a Code tool as its setup says, which may call the
    /// read-only MCP tools and what its `allowed` names.
    pub(crate) fn new(own: Tools, mcp: McpHub, mods: Mods, code: Option<CodeSetup>) -> Self {
        Self {
            base: Arc::new(BaseTools { own, mcp }),
            mods,
            code,
        }
    }

    /// `tools` (the base's), then the Code tool when it is on, all inside
    /// the mods' hooks, less the tools a mod hides. Code calls the WRAPPED
    /// siblings, read per run, so every call it makes passes the hooks too,
    /// and it neither names nor reaches a hidden one.
    ///
    /// `agents` are the agent tools of the agent the list is for: Code calls
    /// those `code_tools` allows too, outside the mods' hooks as the
    /// model's own calls of them are. None: Code is as it always was.
    /// `background`: where its programs run in the background (main's
    /// alone); None, it runs none there.
    fn wrap(&self, mut tools: Tools, agents: &Tools, background: Option<&BackgroundCode>) -> Tools {
        if let Some(code) = self.code_tool(&tools, agents, background) {
            tools.push(code);
        }
        ModTools::wrap(&self.mods, tools)
    }

    /// The Code tool beside `tools` (the base's) and `agents`, as
    /// [`wrap`](Self::wrap) adds it, before the mods' hooks: None when Code
    /// is off.
    fn code_tool(
        &self,
        tools: &Tools,
        agents: &Tools,
        background: Option<&BackgroundCode>,
    ) -> Option<CodeTool> {
        let code = self.code.as_ref()?;
        let hidden = self.mods.disabled_tools();
        let mut names = code_tool_names(tools, &code.allowed);
        names.extend(code_tool_names(agents, &code.allowed));
        names.retain(|name| !hidden.contains(name));
        let wrapped = ModTools::new(self.base.clone(), self.mods.clone());
        let callable = if agents.is_empty() {
            ToolSourceRef::new(wrapped)
        } else {
            ToolSourceRef::new(WithAgents {
                wrapped,
                agents: agents.clone(),
            })
        };
        let tool = code.tool(names, callable);
        Some(match background {
            Some(background) => tool.with_background(background.clone()),
            None => tool,
        })
    }

    /// The Code tool for an agent whose own agent tools are `agents`, as
    /// [`tools`](ToolSource::tools) (or, `callable`, as
    /// [`callable`](ToolSource::callable)) makes it, able to call those
    /// `code_tools` allows, its programs in `background` when there is one.
    /// None when there is no Code tool, or it may call none of them and
    /// runs nothing in the background: the agent's list keeps the Code it
    /// has, byte for byte.
    pub(crate) fn code_for(
        &self,
        agents: &Tools,
        callable: bool,
        background: Option<&BackgroundCode>,
    ) -> Option<ToolRef> {
        let code = self.code.as_ref()?;
        if code_tool_names(agents, &code.allowed).is_empty() && background.is_none() {
            return None;
        }
        let base = if callable {
            self.base.callable()
        } else {
            self.base.tools()
        };
        self.wrap(base, agents, background)
            .get(haest_code::CODE_TOOL_NAME)
            .cloned()
    }
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for WrappedTools {
    fn tools(&self) -> Tools {
        self.wrap(self.base.tools(), &Tools::new(), None)
    }
    fn callable(&self) -> Tools {
        self.wrap(self.base.callable(), &Tools::new(), None)
    }
}

/// What a Code tool that may call an agent's agent tools reaches: the
/// wrapped tools as they are at each run, then those agent tools.
struct WithAgents {
    wrapped: ModTools,
    agents: Tools,
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for WithAgents {
    fn tools(&self) -> Tools {
        self.wrapped.tools().with_all(self.agents.iter().cloned())
    }
    fn callable(&self) -> Tools {
        self.wrapped
            .callable()
            .with_all(self.agents.iter().cloned())
    }
}

/// Main's list: the wrapped tools, main's own (Wait, with durable turns;
/// StopCode, with programs in the background) and main's agent tools (none
/// when `agents` is off). The build puts it behind haest-tools'
/// `DeferredTools`, which defers as the `deferred_tools` setting says.
pub(crate) struct MainTools {
    wrapped: Arc<WrappedTools>,
    hub: Option<SubagentHub>,
    own: Tools,
    /// Where main's Code runs programs in the background (`code_background`).
    background: Option<BackgroundCode>,
}

impl MainTools {
    /// Main's list over `wrapped`, with `own` (main's alone, inside the
    /// mods' hooks already), `hub`'s agent tools for main (None = no agent
    /// tools), and main's Code running programs in `background` (None =
    /// none there).
    pub(crate) fn new(
        wrapped: Arc<WrappedTools>,
        hub: Option<SubagentHub>,
        own: Tools,
        background: Option<BackgroundCode>,
    ) -> Self {
        Self {
            wrapped,
            hub,
            own,
            background,
        }
    }

    /// The wrapped tools (as [`callable`](ToolSource::callable) has them
    /// when `callable`), then main's own, the mods' tools for main alone
    /// ([`ModTools::wrap_main`]) and its agent tools, less those a
    /// mod hides (the agent tools are not inside the mods' hooks, but a mod
    /// hides any tool). Code calls main's agent tools `code_tools` allows,
    /// and runs its programs in the background when main's may.
    fn with_agents(&self, callable: bool) -> Tools {
        let mut wrapped = if callable {
            self.wrapped.callable()
        } else {
            self.wrapped.tools()
        };
        let hidden = self.wrapped.mods.disabled_tools();
        let shown = |t: &ToolRef| !hidden.iter().any(|h| h == t.name());
        wrapped.extend((&self.own).into_iter().filter(|t| shown(t)).cloned());
        // The mods' tools for main alone (leaving plan mode): never a subagent's.
        wrapped.extend(ModTools::wrap_main(&self.wrapped.mods));
        let agents = self.agents();
        let background = self.background.as_ref();
        if let Some(code) = self.wrapped.code_for(&agents, callable, background) {
            wrapped.push(code);
        }
        wrapped.extend(agents);
        wrapped
    }

    /// Main's agent tools, less those a mod hides.
    fn agents(&self) -> Tools {
        let hidden = self.wrapped.mods.disabled_tools();
        (self.hub.iter())
            .flat_map(|hub| hub.tools_for(&AgentRef::main()))
            .filter(|t| !hidden.iter().any(|h| h == t.name()))
            .collect()
    }

    /// Main's Code tool, for the programs in the background a resume takes
    /// on: it may call what a call of main's Code may (read per run), each
    /// call through the mods' hooks as a program's is. None when no program
    /// runs there (`code_background` off).
    #[cfg(feature = "durable")]
    pub(crate) fn code_behind(&self) -> Option<CodeTool> {
        let background = self.background.as_ref()?;
        let base = self.wrapped.base.callable();
        (self.wrapped).code_tool(&base, &self.agents(), Some(background))
    }
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for MainTools {
    fn tools(&self) -> Tools {
        self.with_agents(false)
    }
    fn callable(&self) -> Tools {
        self.with_agents(true)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use haest_core::ToolRef;
    use haest_tools::{DEFAULT_IMAGE_MODEL, DEFAULT_IMAGE_MODELS};

    use super::*;

    fn names(tools: &[ToolRef]) -> Vec<String> {
        tools.iter().map(|t| t.name().to_string()).collect()
    }

    /// The own tools `picked` names, with no jobs and no image.
    fn build(picked: &BuiltinTools) -> Tools {
        let skills = Skills::new(haest_core::MemFs::new());
        own_tools(
            picked,
            BuiltinOptions::new(),
            TaskBoard::default(),
            skills,
            None,
        )
    }

    /// The `[timeouts]` Bash settings reach the tool the model sees.
    #[test]
    fn bash_says_the_configured_timeouts() {
        let s = Settings {
            timeouts: haest_settings::TimeoutSettings {
                bash: std::time::Duration::from_secs(300),
                bash_max: std::time::Duration::from_secs(1_800),
                ..Default::default()
            },
            ..crate::testkit::settings()
        };
        let bash_only = BuiltinTools::from_words(["bash"]).unwrap();
        let skills = Skills::new(haest_core::MemFs::new());
        let base = crate::caps::builtin_options(&s, None);
        let tools = own_tools(&bash_only, base, TaskBoard::default(), skills, None);
        let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
        assert!(
            bash.description()
                .contains("Default timeout 300s, max 1800s"),
            "{}",
            bash.description()
        );
    }

    #[test]
    fn every_tools_word_picks_a_built_in_and_every_built_in_has_a_word() {
        for word in BuiltinTools::WORDS {
            let one = BuiltinTools::from_words([*word]).unwrap();
            assert!(!build(&one).is_empty(), "{word} picks nothing");
        }
        for tool in build(&BuiltinTools::ALL) {
            let builtin = haest_tools::BuiltinTool::of(tool.name());
            assert!(
                builtin.is_some_and(|b| BuiltinTools::WORDS.contains(&b.as_str())),
                "{}",
                tool.name()
            );
        }
    }

    #[test]
    fn task_and_skill_tools_follow_their_switches() {
        assert!(build(&BuiltinTools::NONE).is_empty());
        let with = names(&build(&BuiltinTools {
            tasks: true,
            skill: true,
            ..BuiltinTools::NONE
        }));
        assert!(
            with.contains(&"Skill".to_string()) && with.len() > 1,
            "{with:?}"
        );
        assert!(!with.contains(&"Read".to_string()));
    }

    #[test]
    fn generate_image_needs_the_switch_and_a_key_the_host_answers_and_says_when_it_has_none() {
        let on = Settings {
            image: true,
            ..crate::testkit::settings()
        };
        let keys = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let with_key = keys(&[("OPENROUTER_API_KEY", "k")]);
        let off = crate::testkit::settings();
        assert!(image_options(&off, &with_key).unwrap().is_none());
        assert_eq!(image_options(&on, &keys(&[])).unwrap_err(), NoImageKey);
        let opts = image_options(&on, &with_key).unwrap().unwrap();
        assert_eq!(opts.base_url(), haest_core::__private::OPENROUTER_URL);
        assert_eq!(opts.model(), DEFAULT_IMAGE_MODEL);
        assert_eq!(opts.models(), DEFAULT_IMAGE_MODELS);
        let local = keys(&[
            ("OPENROUTER_API_KEY", "k"),
            ("OPENROUTER_BASE_URL", "http://l/v1"),
        ]);
        let opts = image_options(&on, &local).unwrap().unwrap();
        assert_eq!(opts.base_url(), "http://l/v1");
    }

    #[test]
    fn the_image_settings_put_the_chosen_model_first_once() {
        let key = HashMap::from([("OPENROUTER_API_KEY".to_string(), "k".to_string())]);
        let with = |model: Option<&str>, others: Option<Vec<&str>>| {
            let s = Settings {
                image: true,
                image_model: model.map(String::from),
                image_models: others.map(|o| o.into_iter().map(String::from).collect()),
                ..crate::testkit::settings()
            };
            image_options(&s, &key).unwrap().unwrap().models().to_vec()
        };
        assert_eq!(with(None, None), DEFAULT_IMAGE_MODELS);
        let chosen = with(Some("x/pic"), Some(vec!["a/one", "x/pic", "b/two"]));
        assert_eq!(chosen, ["x/pic", "a/one", "b/two"]);
        assert_eq!(with(Some("x/pic"), Some(vec![])), ["x/pic"]);
        let first = with(Some("x/pic"), None);
        assert_eq!(first[0], "x/pic");
        assert_eq!(first.len(), DEFAULT_IMAGE_MODELS.len() + 1);
    }
}
