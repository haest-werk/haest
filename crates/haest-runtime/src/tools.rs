//! The tools a conversation offers: [`own_tools`], [`WrappedTools`], [`MainTools`].

use std::sync::Arc;

use haest_code::{BackgroundCode, CodeTool, code_tool_names};
use haest_core::{ToolRef, Tools, skills::Skills, task_board::TaskBoard, tool::ToolSource};
use haest_mcp::McpHub;
use haest_mods::{ModTools, Mods};
use haest_settings::BuiltinTools;
use haest_tools::{
    AgentRef, BuiltinOptions, GenerateImageOptions, GenerateImageTool, SkillToolOptions,
    SubagentHub, WebSearchTool, builtin_tools_where,
};

use crate::{code::CodeSetup, refused::RefusedTools};

/// Everything but MCP: the built-ins, task tools, Skill (over the host's Fs:
/// a user skill lives outside any sandbox mount), GenerateImage and
/// WebSearch.
///
/// The first part of the tools a conversation offers, each only when its
/// setting turns it on: the built-ins `tools` names (Bash with background
/// jobs in the real workspace), the task list, Skill, GenerateImage
/// (`image`), WebSearch (`web_search = "exa"` with an Exa key), and every
/// connected MCP server's tools (`mcp`); the Code tool
/// over them (`code`); all of it inside the mods' `tool.before` /
/// `tool.after` hooks -- [`WrappedTools`], the list every subagent starts
/// from. Main's list ([`MainTools`]) adds main's agent tools (`agents`), NOT
/// mod-wrapped; the build defers the MCP schemas behind ToolSearch
/// (`deferred_tools`) so a big server does not ride on every call.
///
/// `picked` is the `tools` setting: only the built-ins it names are made.
/// They are built on `base` ([`builtin_options`](crate::caps::builtin_options):
/// Bash's and WebFetch's timeouts, Bash's jobs hub), the task tools work on
/// `board`, Skill offers what `skills` holds when it is called,
/// GenerateImage is there when `image` is
/// ([`image_options`](crate::image::image_options)), and WebSearch when
/// `search` is ([`web_search`](crate::web_search::web_search)).
pub(crate) fn own_tools(
    picked: &BuiltinTools,
    base: BuiltinOptions,
    board: TaskBoard,
    skills: Skills,
    image: Option<GenerateImageOptions>,
    search: Option<WebSearchTool>,
) -> Tools {
    let opts = base
        .with_tasks(board)
        .with_skill(SkillToolOptions::new(skills));
    let mut tools = builtin_tools_where(|t| picked.has(t.as_str()), opts)
        .expect("every option a built-in needs is given");
    if let Some(opts) = image {
        tools.push(GenerateImageTool::new(opts));
    }
    if let Some(search) = search {
        tools.push(search);
    }
    tools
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
    /// The tools refused for the session: every agent's list and every
    /// Code program answers a call of one as refused.
    pub(crate) refused: RefusedTools,
}

impl WrappedTools {
    /// `own` and `mcp`'s tools inside `mods`' hooks. `code`: None = no Code
    /// tool; Some = a Code tool as its setup says, which may call the
    /// read-only MCP tools and what its `allowed` names. A call of a tool
    /// in `refused` is answered as refused ([`RefusedTools::guard`]) by
    /// whoever hands an agent its list, and by Code here.
    pub(crate) fn new(
        own: Tools,
        mcp: McpHub,
        mods: Mods,
        code: Option<CodeSetup>,
        refused: RefusedTools,
    ) -> Self {
        Self {
            base: Arc::new(BaseTools { own, mcp }),
            mods,
            code,
            refused,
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
        let callable = self.refused.source(CodeReach {
            wrapped: ModTools::new(self.base.clone(), self.mods.clone()),
            agents: agents.clone(),
        });
        let tool = code.tool(names, callable);
        Some(match background {
            Some(background) => tool.with_background(background.clone()),
            None => tool,
        })
    }

    /// Whether a mod hides `tool`.
    #[cfg(feature = "automations")]
    pub(crate) fn hides(&self, tool: &str) -> bool {
        self.mods.disabled_tools().iter().any(|name| name == tool)
    }

    /// A Code tool that no list offers, for a program the human's rules hold:
    /// it reaches what a call of Code does, each call through the mods' hooks,
    /// and may call those of `agents` that `code_tools` allows. None when
    /// Code is off.
    #[cfg(feature = "automations")]
    pub(crate) fn code_alone(&self, agents: &Tools) -> Option<CodeTool> {
        self.code_tool(&self.base.callable(), agents, None)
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

/// What a Code tool reaches: the wrapped tools as they are at each run,
/// then the agent tools it may call. [`WrappedTools::code_tool`] puts it
/// behind the refused set ([`RefusedTools::source`]).
struct CodeReach {
    wrapped: ModTools,
    agents: Tools,
}

#[warn(clippy::missing_trait_methods)]
impl ToolSource for CodeReach {
    fn tools(&self) -> Tools {
        self.wrapped.tools().with_all(self.agents.iter().cloned())
    }
    fn callable(&self) -> Tools {
        (self.wrapped.callable()).with_all(self.agents.iter().cloned())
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
    /// and runs its programs in the background when main's may. The list is
    /// not guarded here: the build guards it ([`RefusedTools::deferred`]).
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
#[path = "tools_tests.rs"]
mod tests;
