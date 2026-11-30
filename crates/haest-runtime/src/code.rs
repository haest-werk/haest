//! What the Code tool is built with ([`CodeSetup`]): the names it may call
//! beyond the file tools, its caps, and the tools its description leaves
//! unlisted (the `code_catalog` setting).

use haest_code::{UnlistedTools, VmCaps};
use haest_core::deferred_tools::DeferMode;
use haest_mcp::{McpServerConfig, mcp_tool_name};
use haest_settings::{CodeCatalog, Settings};

use crate::caps::code_caps;

/// The Code tool's parts the settings decide.
pub(crate) struct CodeSetup {
    /// What `code_tools` adds to the file tools.
    pub(crate) extra: Vec<String>,
    /// What every run is held to.
    pub(crate) caps: VmCaps,
    /// The callable tools its description leaves out, a line per group.
    pub(crate) unlisted: Vec<UnlistedTools>,
}

/// The Code tool's setup; None with `code` off. `servers` are the
/// configured MCP servers.
pub(crate) fn code_setup(s: &Settings, servers: &[McpServerConfig]) -> Option<CodeSetup> {
    s.code.then(|| CodeSetup {
        extra: s.code_tools.clone(),
        caps: code_caps(s),
        unlisted: unlisted(s, servers),
    })
}

/// With `code_catalog = deferred` and MCP tools deferring, one group per
/// configured server: its tools, `mcp__<server>__*` as haest-mcp names them.
/// Made from the configuration alone, so the description's bytes do not
/// move as the servers connect.
fn unlisted(s: &Settings, servers: &[McpServerConfig]) -> Vec<UnlistedTools> {
    if s.code_catalog != CodeCatalog::Deferred || s.deferred_tools == DeferMode::Off {
        return Vec::new();
    }
    servers
        .iter()
        .map(|c| {
            let pattern = format!("{}*", mcp_tool_name(&c.name, ""));
            UnlistedTools::new(pattern, format!("tools of the MCP server {}", c.name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use haest_mcp::McpTransport;

    use super::*;

    fn patterns(s: &Settings, names: &[&str]) -> Vec<String> {
        let servers: Vec<McpServerConfig> = names
            .iter()
            .map(|n| McpServerConfig::new(*n, McpTransport::stdio("srv")))
            .collect();
        let setup = code_setup(s, &servers).expect("code is on");
        setup
            .unlisted
            .iter()
            .map(|u| u.pattern().to_string())
            .collect()
    }

    #[test]
    fn only_the_deferred_catalog_with_deferral_on_holds_servers_back() {
        let on = Settings {
            code: true,
            ..crate::testkit::settings()
        };
        assert!(patterns(&on, &["docs"]).is_empty(), "all, the default");
        let deferred = Settings {
            code_catalog: CodeCatalog::Deferred,
            ..on.clone()
        };
        assert_eq!(
            patterns(&deferred, &["docs", "my.server"]),
            ["mcp__docs__*", "mcp__my_server__*"],
            "named as haest-mcp names their tools"
        );
        let nothing_defers = Settings {
            deferred_tools: DeferMode::Off,
            ..deferred.clone()
        };
        assert!(patterns(&nothing_defers, &["docs"]).is_empty());
        let off = Settings {
            code: false,
            ..deferred
        };
        assert!(code_setup(&off, &[]).is_none());
    }
}
