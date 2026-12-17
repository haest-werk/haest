//! What a conversation has to offer a peer ([`of`]): the `inventory`
//! request's reply.

use haest_core::error::report;
use haest_providers::Alias;
use haest_wire::{AliasInfo, Inventory, McpServerInfo};

use crate::{Runtime, Ui};

/// `rt`'s inventory: the tools the model is offered now (a deferred tool
/// not yet loaded is not one), haest's own slash commands then the mods',
/// the skills, each MCP server, connected or failed, the ANVIL kinds the
/// `anvil` setting asks, and every model alias with the spec `/model`
/// would switch to now, where the registry can tell without building a
/// provider or asking for a key
/// ([`peek_model_spec_for`](haest_core::ModelResolver::peek_model_spec_for)): a
/// peer asks this after every turn, and a key command may wait half a
/// minute for a touch. Its Agent tool names no subagent kinds.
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
    let (models, current) = (rt.agent().deps().shared().models(), rt.agent().model_spec());
    let alias = |a: Alias| {
        // Absent both when it would fail and when it is unknown until tried.
        let spec = models
            .peek_model_spec_for(a.name(), Some(current))
            .ok()
            .flatten();
        AliasInfo::new(a.name(), spec).with_user(a.is_user())
    };
    let aliases = rt.model_aliases().aliases();
    offered.aliases = aliases.into_iter().map(alias).collect();
    offered
}
