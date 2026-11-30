//! Which tools a Code program may call: the host's policy.

use haest_core::{__private::name_matches, ToolRef, tool::Tool};

use super::CODE_TOOL_NAME;

/// Whether a Code program may call the tool `t`.
///
/// Yes for an MCP tool (`mcp__...`) that declares itself read-only, and for
/// any name in `allowed`: exact names or `prefix*` patterns
/// (`mcp__github__*`). Never for Code itself, whatever `allowed` says. The
/// host lists what a program may call: haest-runtime lists haest-tools'
/// file tools (`FILE_TOOLS`) and its `code_tools` setting, so Bash, a
/// writing MCP tool or the agent tools get in only through the setting.
///
/// # Examples
///
/// ```
/// use haest_code::code_callable;
/// use haest_core::ToolRef;
/// use haest_tools::{BashTool, FILE_TOOLS, ReadTool};
///
/// let read = ToolRef::new(ReadTool::default());
/// let bash = ToolRef::new(BashTool::default());
/// assert!(code_callable(&*read, &FILE_TOOLS));
/// assert!(!code_callable(&*read, &["Grep"]));
/// assert!(!code_callable(&*bash, &FILE_TOOLS));
/// assert!(code_callable(&*bash, &["Bash"]));
/// ```
pub fn code_callable(t: &dyn Tool, allowed: &[impl AsRef<str>]) -> bool {
    let name = t.name();
    if name == CODE_TOOL_NAME {
        return false;
    }
    (name.starts_with("mcp__") && t.read_only())
        || allowed.iter().any(|p| name_matches(name, p.as_ref()))
}

/// The names of `tools` a Code program may call ([`code_callable`] with
/// `allowed`), in their order: what [`CodeTool::new`](super::CodeTool::new) takes.
pub fn code_tool_names(tools: &[ToolRef], allowed: &[impl AsRef<str>]) -> Vec<String> {
    tools
        .iter()
        .filter(|t| code_callable(t.as_ref(), allowed))
        .map(|t| t.name().to_string())
        .collect()
}
