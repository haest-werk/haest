//! What the Code tool is built with ([`CodeSetup`]): the names it may call
//! beyond the file tools, its caps, its list's budget, and the tools its
//! description leaves unlisted (the `code_catalog` settings); and where
//! main's runs programs in the background ([`code_background`]).

use haest_code::{BackgroundCode, CodeTool, UnlistedTools, VmCaps};
use haest_core::deferred_tools::DeferMode;
use haest_mcp::{McpServerConfig, mcp_tool_prefix};
use haest_settings::{CodeCatalog, Settings};
use haest_tools::{FILE_TOOLS, Inbox};

use crate::{caps::code_caps, inbox::InboxSender};

/// The Code tool's parts the settings decide.
pub(crate) struct CodeSetup {
    /// The names a program may call beyond the read-only MCP tools: the
    /// file tools, then `code_tools` (exact, or `prefix*`).
    pub(crate) allowed: Vec<String>,
    /// What every run is held to.
    caps: VmCaps,
    /// The most of the description its tool list takes (`code_catalog_tokens`).
    catalog_tokens: usize,
    /// The groups its description may leave out, a line each.
    unlisted: Vec<UnlistedTools>,
    /// `auto`: they leave only as far as the budget needs.
    to_fit: bool,
}

impl CodeSetup {
    /// The Code tool allowed `names` over `callable`, as this setup says.
    pub(crate) fn tool(
        &self,
        names: Vec<String>,
        callable: impl Into<haest_core::ToolSourceRef>,
    ) -> CodeTool {
        let code = CodeTool::new(names, callable)
            .with_caps(self.caps)
            .with_catalog_tokens(self.catalog_tokens);
        if self.to_fit {
            code.with_unlisted_to_fit(self.unlisted.clone())
        } else {
            code.with_unlisted(self.unlisted.clone())
        }
    }
}

/// The Code tool's setup; None with `code` off. `servers` are the
/// configured MCP servers the world starts.
pub(crate) fn code_setup<'a>(
    s: &Settings,
    servers: impl IntoIterator<Item = &'a McpServerConfig>,
) -> Option<CodeSetup> {
    s.code.then(|| CodeSetup {
        allowed: (FILE_TOOLS.iter().map(ToString::to_string))
            .chain(s.code_tools.iter().cloned())
            .collect(),
        caps: code_caps(s),
        // 0 = no budget.
        catalog_tokens: match s.code_catalog_tokens {
            0 => usize::MAX,
            n => n,
        },
        unlisted: server_groups(s, servers),
        to_fit: s.code_catalog == CodeCatalog::Auto,
    })
}

/// Where main's Code runs programs in the background: None unless the
/// Code tool is on (`code_on`) and `code_background` too. Each runs up to
/// `timeouts.javascript.code_background`; what it printed goes to `inbox`,
/// a turn of main's own, as a background subagent's answer does.
pub(crate) fn code_background(
    s: &Settings,
    code_on: bool,
    inbox: &InboxSender,
) -> Option<BackgroundCode> {
    let inbox = inbox.clone();
    (code_on && s.code_background).then(|| {
        BackgroundCode::new(s.timeouts.javascript.code_background, move |text| {
            inbox.submit(text);
        })
    })
}

/// With `code_catalog` past `all` and MCP tools deferring, one group per
/// server: its tools, by the start haest-mcp gives all their names. Made
/// from the configuration alone, so a `deferred` description's bytes do not
/// move as the servers connect. A server whose name is too long for such a
/// start ([`mcp_tool_prefix`]) has none: its tools stay listed.
fn server_groups<'a>(
    s: &Settings,
    servers: impl IntoIterator<Item = &'a McpServerConfig>,
) -> Vec<UnlistedTools> {
    if s.code_catalog == CodeCatalog::All || s.deferred_tools == DeferMode::Off {
        return Vec::new();
    }
    let about = |name: &str| format!("tools of the MCP server {name}");
    (servers.into_iter())
        .filter_map(|c| {
            Some(UnlistedTools::new(
                format!("{}*", mcp_tool_prefix(&c.name)?),
                about(&c.name),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use haest_mcp::{McpTransport, mcp_tool_name};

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
    fn deferred_and_auto_with_deferral_on_hold_servers_back() {
        let on = Settings {
            code: true,
            ..crate::testkit::settings()
        };
        assert!(patterns(&on, &["docs"]).is_empty(), "all, the default");
        for catalog in [CodeCatalog::Deferred, CodeCatalog::Auto] {
            let held = Settings {
                code_catalog: catalog,
                ..on.clone()
            };
            assert_eq!(
                patterns(&held, &["docs", "my.server"]),
                ["mcp__docs__*", "mcp__my_server__*"],
                "named as haest-mcp names their tools"
            );
            let to_fit = code_setup(&held, &[]).map(|c| c.to_fit);
            assert_eq!(to_fit, Some(catalog == CodeCatalog::Auto));
            let nothing_defers = Settings {
                deferred_tools: DeferMode::Off,
                ..held
            };
            assert!(patterns(&nothing_defers, &["docs"]).is_empty());
        }
        let off = Settings { code: false, ..on };
        assert!(code_setup(&off, &[]).is_none());
    }

    /// The setting's default budget is haest-code's own, so leaving it
    /// unset keeps the list as it was. What 0 does: tests/code_catalog.rs.
    #[test]
    fn the_default_budget_is_haest_codes() {
        let s = crate::testkit::settings();
        assert_eq!(s.code_catalog_tokens, haest_code::CATALOG_TOKENS);
    }

    /// A group's line stands for a server's tools only if its pattern
    /// matches every name haest-mcp gives them, a long one cut and tagged
    /// included; a server whose names cannot all match gets no line.
    #[test]
    fn a_group_pattern_matches_every_tool_name_of_its_server() {
        let deferred = Settings {
            code: true,
            code_catalog: CodeCatalog::Deferred,
            ..crate::testkit::settings()
        };
        for len in [1, 40, 48, 49, 50, 57, 58, 80] {
            let server = "s".repeat(len);
            let found = patterns(&deferred, &[&server]);
            assert_eq!(found.len(), usize::from(len <= 49), "server of {len}");
            for pattern in found {
                for tool in ["get", "warehouse_list", &"t".repeat(90)] {
                    let name = mcp_tool_name(&server, tool);
                    assert!(
                        haest_core::__private::name_matches(&name, &pattern),
                        "server of {len}: {name} not in {pattern}"
                    );
                }
            }
        }
    }
}
