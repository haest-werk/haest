//! What a conversation offers, as a peer asks it: the tools the model sees,
//! the mods' commands, the skills found, and each MCP server, connected or
//! failed with its reason.

use std::sync::Arc;

use haest_core::{fs::MemFs, skills::SkillSources};
use haest_mcp::{McpServerConfig, McpTransport};
use haest_session::{Hub, start};
use haest_settings::Settings;
use haest_wire::McpState;
use rmcp::ServiceExt;

use super::{
    Gateway, hardcoded,
    session::{Echo, built},
};

#[tokio::test]
async fn the_inventory_lists_what_the_conversation_offers() {
    let fs = Arc::new(MemFs::from_files([(
        "/h/.claude/skills/review/SKILL.md",
        "---\nname: review\ndescription: reviews a change\n---\n\nReview it.\n",
    )]));
    let settings = Settings {
        mods: true,
        skills: SkillSources::ALL,
        ..hardcoded()
    };
    let hub = Hub::new("s1");
    let rt = built(&fs, settings, Gateway::default(), &hub).await;
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        if let Ok(running) = Echo.serve(server).await {
            let _ = running.waiting().await;
        }
    });
    rt.mcp().connect_transport("echo", client).await;
    let broken = McpServerConfig::new("broken", McpTransport::stdio("/no/such/program"));
    rt.mcp().connect(&[broken]).await;
    let session = start(rt, hub);

    let offered = session.inventory().await.unwrap();
    session.close().await;

    assert_eq!(offered.version, env!("CARGO_PKG_VERSION"));
    assert!(
        offered.tools.contains(&"Read".to_string()),
        "{:?}",
        offered.tools
    );
    let own: Vec<String> = (crate::BUILTIN_COMMANDS.iter())
        .map(|c| c.name.to_string())
        .collect();
    assert!(
        offered.commands.starts_with(&own),
        "haest's own first: {:?}",
        offered.commands
    );
    assert!(
        offered.commands.contains(&"plan".to_string()),
        "then the mods': {:?}",
        offered.commands
    );
    assert_eq!(offered.skills, ["review"]);
    let servers: Vec<_> = (offered.mcp_servers.iter())
        .map(|s| (s.name.as_str(), s.status, s.error.is_some()))
        .collect();
    assert_eq!(
        servers,
        [
            ("echo", McpState::Connected, false),
            ("broken", McpState::Failed, true),
        ]
    );
}
