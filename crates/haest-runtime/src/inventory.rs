//! What a conversation has to offer a peer ([`of`]): the `inventory`
//! request's reply.

use haest_core::error::report;
use haest_wire::{AliasInfo, Inventory, McpServerInfo};

use crate::{Runtime, Ui};

/// `rt`'s inventory: the tools the model is offered now (a deferred tool
/// not yet loaded is not one), haest's own slash commands then the mods',
/// the skills, each MCP server, connected or failed, the ANVIL kinds the
/// `anvil` setting asks, and every model alias with the spec `/model`
/// would switch to now. Its Agent tool names no subagent kinds.
pub(crate) fn of<U: Ui>(rt: &Runtime<U>) -> Inventory {
    let mut offered = Inventory::new(env!("CARGO_PKG_VERSION"));
    let tools = rt.agent().deps().tools().tools();
    offered.tools = tools.iter().map(|t| t.name().to_string()).collect();
    let own = crate::BUILTIN_COMMANDS.iter().map(|c| c.name.to_string());
    offered.commands = own.chain(rt.mods().commands()).collect();
    offered.skills = rt.skills().list().into_iter().map(|s| s.name).collect();
    let mcp = rt.mcp();
    let connected = mcp.servers().into_iter().map(McpServerInfo::connected);
    let failed =
        (mcp.failures().into_iter()).map(|f| McpServerInfo::failed(f.name(), report(f.error())));
    offered.mcp_servers = connected.chain(failed).collect();
    let anvil = rt.hooks().settings().anvil.words();
    offered.anvil = anvil.into_iter().map(String::from).collect();
    let aliases = crate::alias::resolved(rt);
    offered.aliases = (aliases.iter())
        .map(|(a, now)| AliasInfo::new(a.name(), now.as_ref().ok().cloned()).with_user(a.is_user()))
        .collect();
    offered
}
